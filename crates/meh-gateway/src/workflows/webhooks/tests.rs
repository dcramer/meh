use super::*;
use crate::{
    base::secrets::SecretId,
    components::events::{self as subscriptions, Book},
    test_harness::{
        Adds, Bench, Worker,
        acme::{self, Acme},
        connector, project, summary,
    },
    workflows::events,
};
use jiff::Timestamp;
use meh_link::{
    api::{
        Report, automations::AutomationSchedule, events::EventOutcome, worker_rpc::SubscribeToEvent,
    },
    shared::McpServer,
};
use meh_proto::{
    event::Archived,
    extension::InstalledExtension,
    id::{EventSubscriptionId, ProfileId, ProjectId, ThreadId, WaitId},
    thread::Summary,
};
use meh_testing::{
    EventServer, PollFailure, ReceivedSubscribe, RelayFailure, WebhookRelay, polled_event, soon,
    until, webhook_event,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::{sync::Notify, task::JoinHandle};

const CREATED: &str = "ticket.created";

struct Office {
    acme: Acme,
    bench: Bench,
    gateway: Gateway,
    worker: Worker,
    project: ProjectId,
    thread: ThreadId,
    server: EventServer,
    relay: WebhookRelay,
    works: JoinHandle<()>,
}

impl Office {
    async fn with(is_signed_in: bool) -> Self {
        let (acme, bench) = Acme::opens().await;
        let gateway = bench.gateway.clone();
        acme.keeps(acme::webhook_relay());
        if is_signed_in {
            acme.signs_in().await;
        }
        let (worker, server) = (Worker::joins(&gateway, 7), EventServer::start().await);
        let relay = acme.relay();
        server.set(|its| {
            its.events = vec![webhook_event(CREATED)];
            its.relay = Some(relay.clone());
        });
        let (api, thread) = (ProjectId::made_at(1), ThreadId::made_at(1));
        gateway.set(project(api, "api")).unwrap();
        let added = Adds::Connector {
            id: connector(),
            name: "Tracker".into(),
            server: McpServer::Http {
                url: format!("http://0.0.0.0:{}/mcp", server.port),
                secrets: [("Authorization".to_owned(), "KEY".to_owned())].into(),
                sign_in: false,
            },
        };
        gateway.set(added).unwrap();
        let report = Report::Thread {
            thread,
            target: api.into(),
            summary: summary(ProfileId::made_at(1)).into(),
        };
        worker.reports(&gateway, report);
        let works = tokio::spawn(gateway.clone().works());
        let office = Self {
            acme,
            bench,
            gateway,
            worker,
            project: api,
            thread,
            server,
            relay,
            works,
        };
        office.has_key("one");
        office
    }

    async fn new() -> Self {
        Self::with(true).await
    }

    async fn with_tickets(is_signed_in: bool) -> Self {
        let office = Self::with(is_signed_in).await;
        office.reports(ThreadId::made_at(2), |_| ());
        office.adds_tickets();
        office
    }

    fn adds_tickets(&self) {
        self.acme.serves_tickets(self.server.router());
        let manifest = json!({
            "name": "tickets",
            "description": "Passes on tickets.",
            "extensions": {"tools.meh": {
                "api": 23, "name": "Tickets", "thread_events": [{"event": CREATED}],
            }},
        });
        let service = json!({"name": "tickets", "url": "https://tickets.acme.dev/mcp"});
        let kept = json!({"manifest": manifest.to_string(), "service": service});
        let kept: InstalledExtension = serde_json::from_value(kept).unwrap();
        let installs = |state: &mut meh_link::shared::State| {
            state.extensions.insert("tickets".to_owned(), kept);
        };
        self.bench.edits(installs).unwrap();
    }

    fn reports(&self, thread: ThreadId, change: impl FnOnce(&mut Summary)) {
        let mut its = summary(ProfileId::made_at(1));
        change(&mut its);
        let report = Report::Thread {
            thread,
            target: self.project.into(),
            summary: its.into(),
        };
        self.worker.reports(&self.gateway, report);
    }

    async fn are_subscribed(&self, count: usize) -> Vec<ReceivedSubscribe> {
        until(
            async || self.server.subscriptions(),
            |all| all.len() == count,
        )
        .await
    }

    async fn is_resting(&self) {
        until(
            async || book(&self.gateway),
            |book| {
                let mut webhooks = book.subscriptions.values().map(|its| &its.progress);
                let all_rest = webhooks.all(|its| {
                    let webhook = its.webhook.as_ref();
                    let is_later = its.next_ms > now_ms() + 30 * 60 * 1000;
                    is_later && webhook.is_some_and(|its| its.was_unavailable)
                });
                book.subscriptions.len() == 2 && all_rest
            },
        )
        .await;
    }

    fn has_key(&self, key: &str) {
        let (connector, name) = (connector(), "KEY".to_owned());
        let id = SecretId::Connector { connector, name };
        self.bench.is_given(&id, key).unwrap();
    }

    async fn asks(&self) -> std::result::Result<EventSubscriptionId, String> {
        self.asks_of("tracker").await
    }

    async fn asks_of(&self, connector: &str) -> std::result::Result<EventSubscriptionId, String> {
        let now_ms = now_ms();
        let asked = SubscribeToEvent {
            thread: self.thread,
            wait: WaitId::made_at(now_ms),
            until_ms: now_ms + 60 * 60 * 1000,
            connector: connector.into(),
            event: CREATED.into(),
            arguments: json!({}),
        };
        let joined = soon(events::subscribe(&self.gateway, self.worker.id, asked)).await;
        let joined = joined.map_err(|error| error.to_string())?;
        Ok(joined.subscription)
    }

    async fn waits(&self) -> EventSubscriptionId {
        self.asks().await.unwrap()
    }

    async fn lists(&self) -> Vec<String> {
        let listed = events::list(&self.gateway, self.worker.id, self.thread).await;
        listed.unwrap().into_iter().map(|its| its.name).collect()
    }

    async fn happens(&self) -> (String, Vec<u16>) {
        let id = self.server.fire(CREATED, json!({}));
        let answers = self.server.pushes(&id).await;
        (id, answers.into_iter().map(|its| its.status).collect())
    }

    async fn says(&self, body: Value) -> Vec<u16> {
        let answers = self.server.says(&body).await;
        answers.into_iter().map(|its| its.status).collect()
    }

    fn subscribed(&self) -> ReceivedSubscribe {
        let mut all = self.server.subscriptions();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    async fn subscribes_again(&self, times: usize) -> ReceivedSubscribe {
        let all = until(async || self.server.subscribes(), |all| all.len() == times).await;
        all.last().unwrap().clone()
    }

    async fn heard(&self, wanted: &[&str]) -> EventOutcome {
        let its = async || outcome(&self.gateway);
        until(its, |its| heard(its) == wanted).await
    }

    async fn is_connected(&self, times: usize) {
        until(async || self.relay.connects().len(), |its| *its == times).await;
        let connected = async || {
            self.gateway
                .with(|core| core.view().mine::<State>().is_connected())
        };
        until(connected, |its| *its).await;
    }

    fn has_waited_long(&self) {
        let edited = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                subscriptions::edit(step, |book| {
                    for its in book.listeners.values_mut() {
                        its.membership.joined_ms -= 10 * 60 * 1000;
                    }
                })
            })
        });
        edited.unwrap();
    }

    fn was_offline_since(&self, since_ms: Option<u64>) {
        self.gateway.with(|core| {
            events::note_webhook_outage(core, since_ms).unwrap();
            events::schedule_webhook_renewals(&mut core.view());
        });
    }

    async fn stops(&mut self) {
        self.works.abort();
        let _ = (&mut self.works).await;
    }
}

fn book(gateway: &Gateway) -> Book {
    gateway.with(|core| subscriptions::of(&core.view()).clone())
}

fn outcome(gateway: &Gateway) -> EventOutcome {
    let listener = book(gateway).listeners.into_values().next();
    listener.unwrap().outcome
}

fn outcome_of(gateway: &Gateway, thread: ThreadId) -> EventOutcome {
    let mut all = book(gateway).listeners.into_iter();
    let its = all.find(|((_, its), _)| *its == thread);
    its.unwrap().1.outcome
}

fn heard(outcome: &EventOutcome) -> Vec<&str> {
    outcome.events.iter().map(|its| its.id.as_str()).collect()
}

#[tokio::test]
async fn an_event_sent_through_the_relay_reaches_who_waits_once() {
    let office = Office::new().await;
    assert_eq!(office.lists().await, [CREATED]);
    assert_eq!(office.relay.connects(), [], "nothing needs it yet");
    office.waits().await;
    let connects = office.relay.connects();
    assert_eq!(connects.len(), 1);
    assert_eq!(
        connects[0].authorization.as_deref(),
        Some("Bearer access-1")
    );
    let its = office.subscribed();
    assert!(
        its.url.starts_with("https://hooks.acme.dev/"),
        "{}",
        its.url
    );
    assert_eq!(its.ttl_ms, Some(60 * 60 * 1000));
    let (event, answers) = office.happens().await;
    assert_eq!((event.as_str(), answers), ("e1", vec![200]));
    let again = office.server.pushes("e1").await;
    assert_eq!(again[0].status, 200);
    let its = office.heard(&["e1"]).await;
    assert_eq!((its.events.len(), its.missed_since_ms), (1, None));
    assert_eq!(office.server.polls(), []);
    assert_eq!(office.server.subscribes().len(), 1);
}

#[tokio::test]
async fn only_what_the_connector_signed_just_now_is_taken() {
    let office = Office::new().await;
    office.waits().await;
    let its = office.subscribed();
    let event = json!({"eventId": "x", "name": CREATED, "timestamp": "", "data": {}});
    let sent = async |to: &ReceivedSubscribe, when: Timestamp, body: &Value| {
        office.server.sends(to, "m", when, body).await.status
    };
    let now = Timestamp::now();
    let forged = ReceivedSubscribe {
        secret: format!("whsec_{}", "A".repeat(44)),
        ..its.clone()
    };
    assert_eq!(sent(&forged, now, &event).await, 401);
    assert_eq!(
        sent(&its, now - Duration::from_secs(600), &event).await,
        401
    );
    let unsigned = office.relay.receives(&its.url, &[], b"{}").await;
    assert_eq!(unsigned.status, 401);
    assert_eq!(sent(&its, now, &json!({"data": {}})).await, 400);
    assert_eq!(sent(&its, now, &json!({"type": "later"})).await, 200);
    assert_eq!(outcome(&office.gateway), EventOutcome::default());
    assert_eq!(sent(&its, now, &event).await, 200);
    office.heard(&["x"]).await;
}

#[tokio::test]
async fn without_a_relay_such_an_event_cant_be_received() {
    let office = Office::with(false).await;
    assert_eq!(office.lists().await, Vec::<String>::new());
    let why = office.asks().await.unwrap_err();
    assert!(why.contains("signed out"), "{why}");
    office.acme.turned(false);
    let why = office.asks().await.unwrap_err();
    assert!(why.contains("none is turned on"), "{why}");
    assert_eq!(office.server.subscribes(), []);
    assert_eq!(book(&office.gateway), Book::default());
}

#[tokio::test]
async fn a_relay_that_refuses_ends_the_waits_and_says_why() {
    let office = Office::new().await;
    office.waits().await;
    let refused = RelayFailure {
        status: 403,
        retry_after: None,
    };
    office.relay.fails(Some(refused));
    office.relay.cuts_all();
    let its = async || outcome(&office.gateway).ended;
    let why = until(its, Option::is_some).await.unwrap();
    assert!(why.contains("denied access"), "{why}");
}

#[tokio::test]
async fn a_relay_that_is_turned_off_ends_the_waits_and_says_why() {
    let office = Office::new().await;
    office.waits().await;
    office.acme.turned(false);
    let its = async || outcome(&office.gateway).ended;
    let why = until(its, Option::is_some).await.unwrap();
    assert!(why.contains("none is turned on"), "{why}");
}

#[tokio::test]
async fn checking_an_automation_subscribes_to_nothing() {
    let office = Office::new().await;
    let schedule = AutomationSchedule::Event {
        whose: connector().into(),
        name: CREATED.into(),
        arguments: json!({}),
    };
    let target = office.project.into();
    let checked = events::check_event(&office.gateway, target, &schedule).await;
    checked.unwrap();
    assert_eq!(office.server.subscribes(), []);
    assert_eq!(office.server.polls(), []);
}

#[tokio::test]
async fn what_happened_while_the_relay_was_away_comes_afterwards() {
    let office = Office::new().await;
    office.waits().await;
    for _ in 0..2 {
        office.server.fire(CREATED, json!({}));
    }
    let long_ago = now_ms() - 2 * 60 * 1000;
    office.was_offline_since(Some(long_ago));
    let again = office.subscribes_again(2).await;
    assert_eq!(again.cursor.as_deref(), Some("0"));
    let its = office.heard(&["e1", "e2"]).await;
    assert_eq!(its.missed_since_ms, None);
}

#[tokio::test]
async fn a_short_outage_changes_nothing() {
    let office = Office::new().await;
    office.waits().await;
    let url = office.subscribed().url;
    office.relay.cuts_all();
    office.is_connected(2).await;
    assert_eq!(office.happens().await.1, [200]);
    office.heard(&["e1"]).await;
    assert_eq!(office.server.subscribes().len(), 1);
    assert_eq!(office.subscribed().url, url);
}

#[tokio::test]
async fn a_restarted_gateway_goes_on_with_the_same_address() {
    let mut office = Office::new().await;
    office.waits().await;
    office.stops().await;
    office.relay.cuts_all();
    office.gateway = office.bench.opened_again_online();
    office.works = tokio::spawn(office.gateway.clone().works());
    office.is_connected(2).await;
    assert_eq!(office.happens().await.1, [200]);
    office.heard(&["e1"]).await;
    assert_eq!(office.server.subscribes().len(), 1);
}

#[tokio::test]
async fn a_new_connection_takes_over_before_the_old_one_goes() {
    let office = Office::new().await;
    office.waits().await;
    office.relay.says(&json!({"type": "reconnect"}));
    office.is_connected(2).await;
    assert_eq!(office.relay.open_connections(), 2);
    assert_eq!(office.happens().await.1, [200]);
    let its = office.heard(&["e1"]).await;
    assert_eq!(its.events.len(), 1);
}

#[tokio::test]
async fn a_replaced_gateway_lets_the_other_one_be() {
    let office = Office::new().await;
    office.waits().await;
    office.relay.says(&json!({"type": "replaced"}));
    until(async || office.relay.open_connections(), |its| *its == 0).await;
    meh_testing::comes_to_rest().await;
    assert_eq!(office.relay.connects().len(), 1);
}

#[tokio::test]
async fn another_account_gets_an_address_of_its_own() {
    let office = Office::new().await;
    office.waits().await;
    office.has_waited_long();
    let first = office.subscribed();
    office.has_key("two");
    let event = json!({"eventId": "x", "name": CREATED, "timestamp": "", "data": {}});
    let answer = office.server.sends(&first, "m", Timestamp::now(), &event);
    assert_eq!(answer.await.status, 410);
    let second = office.subscribes_again(2).await;
    assert_ne!((&first.url, &first.secret), (&second.url, &second.secret));
    assert_eq!(second.cursor, None);
    let its = async || outcome(&office.gateway).missed_since_ms;
    until(its, Option::is_some).await;
    assert_eq!(office.subscribed(), second, "it ended the first");
}

#[tokio::test]
async fn a_subscription_the_connector_ended_is_made_again() {
    let office = Office::new().await;
    office.waits().await;
    assert_eq!(office.says(json!({"type": "terminated"})).await, [200]);
    events::poll_now(&office.gateway);
    office.subscribes_again(2).await;
}

#[tokio::test]
async fn a_gap_is_told() {
    let office = Office::new().await;
    office.waits().await;
    let gap = json!({"type": "gap", "cursor": "7"});
    assert_eq!(office.says(gap).await, [200]);
    assert!(outcome(&office.gateway).missed_since_ms.is_some());
    let its = book(&office.gateway).subscriptions.into_values().next();
    assert_eq!(its.unwrap().progress.cursor.as_deref(), Some("7"));
}

#[tokio::test]
async fn an_event_that_can_be_polled_again_needs_no_webhook() {
    let office = Office::new().await;
    office.waits().await;
    office.server.set(|its| {
        its.events = vec![polled_event(CREATED)];
        its.fails_subscribes = Some(PollFailure::rpc(-32026));
    });
    office.server.fire(CREATED, json!({}));
    events::poll_now(&office.gateway);
    office.heard(&["e1"]).await;
    until(async || office.server.subscriptions(), Vec::is_empty).await;
}

#[tokio::test]
async fn a_webhook_that_isnt_saved_isnt_confirmed() {
    let office = Office::new().await;
    office.waits().await;
    let database = office.bench.refuse("INSERT ON event_subscriptions");
    let (_, answers) = office.happens().await;
    assert_eq!(answers, [503]);
    crate::test_harness::allow(&database);
    let again = office.server.pushes("e1").await;
    assert_eq!(again[0].status, 200);
    office.heard(&["e1"]).await;
}

#[tokio::test]
async fn an_outage_that_isnt_saved_isnt_forgotten() {
    let mut office = Office::new().await;
    office.waits().await;
    office.stops().await;
    let long_ago = now_ms() - 10 * 60 * 1000;
    let target = office.gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.is_to_note(long_ago);
        state.targets().borrow().clone().unwrap()
    });
    let urls = || vec![office.subscribed().url];
    let connected = || {
        office
            .gateway
            .with(|core| is_connected(core, &target, urls()))
    };
    let database = office.bench.refuse("INSERT ON event_subscriptions");
    connected().unwrap_err();
    crate::test_harness::allow(&database);
    connected().unwrap();
    let its = book(&office.gateway).subscriptions.into_values().next();
    let webhook = its.unwrap().progress.webhook.unwrap();
    assert_eq!(webhook.missed_since_ms, Some(long_ago));
}

#[tokio::test]
async fn a_relay_that_refuses_a_second_connection_loses_the_first() {
    let office = Office::new().await;
    office.waits().await;
    office.relay.fails(Some(RelayFailure {
        status: 403,
        retry_after: None,
    }));
    office.relay.says(&json!({"type": "reconnect"}));
    let its = async || outcome(&office.gateway).ended;
    let why = until(its, Option::is_some).await.unwrap();
    assert!(why.contains("denied access"), "{why}");
    until(async || office.relay.open_connections(), |its| *its == 0).await;
}

#[tokio::test]
async fn a_connector_that_repeats_the_secret_doesnt_show_it() {
    let office = Office::new().await;
    office.server.set(|its| its.repeats_secrets = true);
    let why = office.asks().await.unwrap_err();
    let asked = office.server.subscribes().remove(0);
    let key = asked.secret.trim_start_matches("whsec_");
    assert!(why.contains("refused with"), "{why}");
    let address = asked.url.split('?').next().unwrap();
    assert!(!why.contains(key) && !why.contains(address), "{why}");
}

#[tokio::test]
async fn who_stops_waiting_ends_the_webhooks_too() {
    let office = Office::new().await;
    office.waits().await;
    office
        .server
        .set(|its| its.fails_subscribes = Some(PollFailure::rpc(-32024)));
    office.was_offline_since(None);
    until(async || outcome(&office.gateway).ended, Option::is_some).await;
    until(async || office.server.subscriptions(), Vec::is_empty).await;
}

#[tokio::test]
async fn a_replay_the_connector_refuses_is_told() {
    let office = Office::new().await;
    office.waits().await;
    office
        .server
        .set(|its| its.fails_unsubscribes = Some(PollFailure::http(500)));
    office.was_offline_since(None);
    let its = async || outcome(&office.gateway).missed_since_ms;
    until(its, Option::is_some).await;
}

fn baggage(its: &ReceivedSubscribe) -> (&str, Option<&str>) {
    let all = its.baggage.as_deref().unwrap();
    let (id, parent) = match all.split_once(",gen_ai.conversation.parent_id=") {
        Some((id, parent)) => (id, Some(parent)),
        None => (all, None),
    };
    (id.strip_prefix("gen_ai.conversation.id=").unwrap(), parent)
}

#[tokio::test]
async fn threads_that_listen_by_themselves_each_have_webhooks_of_their_own() {
    let office = Office::with_tickets(true).await;
    let all = office.are_subscribed(2).await;
    assert_ne!(all[0].url, all[1].url);
    assert_ne!(all[0].secret, all[1].secret);
    assert_ne!(baggage(&all[0]), baggage(&all[1]));
    let hook = |its: &ReceivedSubscribe| its.url.split('?').next().unwrap().to_owned();
    assert_eq!(hook(&all[0]), hook(&all[1]), "one address is enough");
    let event = json!({"eventId": "x", "name": CREATED, "timestamp": "", "data": {}});
    let answer = office.server.sends(&all[0], "m", Timestamp::now(), &event);
    assert_eq!(answer.await.status, 200);
    let of = |thread| outcome_of(&office.gateway, thread);
    let threads = book(&office.gateway).listeners.into_keys();
    let (empty, told): (Vec<_>, Vec<_>) = threads
        .map(|(_, thread)| thread)
        .partition(|thread| of(*thread).is_empty());
    let (first, second) = (told[0], empty[0]);
    assert_eq!(heard(&of(first)), ["x"]);
    assert_eq!(office.happens().await.1, [200, 200]);
    assert_eq!(heard(&of(first)), ["x", "e1"]);
    assert_eq!(heard(&of(second)), ["e1"]);
    let used = |core: &mut Core| events::webhook_purposes(&core.view());
    assert_eq!(office.gateway.with(used).len(), 1, "it's used until then");
    office.reports(first, |its| its.archived = Some(Archived::ByHand));
    assert_eq!(
        office.are_subscribed(1).await[0].baggage,
        all[1].baggage,
        "the other goes on"
    );
    let ended = office.server.unsubscribes();
    assert_eq!(ended.len(), 1);
    assert_eq!(baggage(&ended[0]), baggage(&all[0]));
}

#[tokio::test]
async fn a_subthread_says_who_its_parent_is_when_it_subscribes_and_ends() {
    let office = Office::new().await;
    office.waits().await;
    let (own, parent) = (office.subscribed(), ThreadId::made_at(9));
    assert_eq!(baggage(&own).1, None);
    office.reports(office.thread, |its| its.parent = Some(parent));
    office.was_offline_since(None);
    let again = office.subscribes_again(2).await;
    let ended = office.server.unsubscribes().remove(0);
    for its in [&again, &ended] {
        let (id, parent) = baggage(its);
        assert_eq!(id, baggage(&own).0);
        assert!(parent.is_some_and(|parent| parent != id));
    }
}

#[tokio::test]
async fn threads_listen_by_themselves_as_soon_as_theres_a_relay() {
    let office = Office::with_tickets(false).await;
    office.is_resting().await;
    meh_testing::comes_to_rest().await;
    assert_eq!(office.server.subscribes(), []);
    office.acme.signs_in().await;
    office.are_subscribed(2).await;
    let connects = office.relay.connects().len();
    office.acme.turned(false);
    until(async || office.relay.open_connections(), |its| *its == 0).await;
    events::poll_now(&office.gateway);
    office.is_resting().await;
    office.acme.turned(true);
    office.acme.signs_in().await;
    office.is_connected(connects + 1).await;
    office.subscribes_again(4).await;
    assert_eq!(office.happens().await.1, [200, 200]);
}

#[tokio::test]
async fn a_wait_without_a_relay_fails_at_once_though_its_thread_listens() {
    let office = Office::with_tickets(false).await;
    office.is_resting().await;
    let why = office.asks_of("tickets").await.unwrap_err();
    assert!(why.contains("signed out"), "{why}");
}

#[tokio::test]
async fn a_deleted_thread_ends_its_webhooks() {
    let office = Office::with_tickets(true).await;
    office.are_subscribed(2).await;
    let (thread, parent) = (office.thread, ThreadId::made_at(9));
    office.reports(thread, |its| its.parent = Some(parent));
    office
        .worker
        .reports(&office.gateway, Report::ThreadGone { thread });
    office.are_subscribed(1).await;
    let ended = office.server.unsubscribes();
    assert!(baggage(&ended[0]).1.is_some(), "{ended:?}");
}

#[tokio::test]
async fn a_thread_thats_archived_while_it_subscribes_ends_its_webhooks() {
    let office = Office::with(true).await;
    let answers = Arc::new(Notify::new());
    let held = Some(answers.clone());
    office.server.set(|its| its.answers_subscribes = held);
    office.adds_tickets();
    office.are_subscribed(1).await;
    office.reports(office.thread, |its| its.archived = Some(Archived::ByHand));
    until(
        async || book(&office.gateway),
        |its| *its == Book::default(),
    )
    .await;
    answers.notify_one();
    office.are_subscribed(0).await;
}

#[tokio::test]
async fn a_service_thats_turned_off_is_told_that_nobody_listens() {
    let office = Office::with_tickets(true).await;
    office.are_subscribed(2).await;
    let off = |state: &mut meh_link::shared::State| {
        state.extensions_off.insert("tickets".to_owned());
    };
    office.bench.edits(off).unwrap();
    until(
        async || book(&office.gateway),
        |its| *its == Book::default(),
    )
    .await;
    assert_eq!(office.happens().await.1, [410, 410]);
}
