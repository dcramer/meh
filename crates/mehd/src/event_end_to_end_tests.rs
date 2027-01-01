use crate::{
    permission_end_to_end_tests::{Both, LinkBreaks},
    runner::{CallContext, HostCall as _},
    tools::Tools,
};
use meh_proto::event::{EventKind, WaitEnd};
use meh_testing::{EventServer, polled_event, soon};
use serde_json::{Value, json};
use std::sync::Arc;

const CREATED: &str = "ticket.created";

struct Desk {
    both: Both,
    tools: Arc<Tools>,
    server: EventServer,
}

impl Desk {
    async fn new() -> Self {
        let server = EventServer::start().await;
        let both = Both::new().await;
        both.office.has_connector("Tracker", server.port);
        both.device.set_state(both.office.gateway.index().state);
        let tools = Tools::new();
        tools.connect(both.device.clone());
        Self {
            both,
            tools,
            server,
        }
    }

    async fn calls(&self, name: &str, arguments: Value) -> (bool, Value) {
        let context = CallContext {
            call_id: None,
            run_id: None,
            after_seq: 0,
            replayed: false,
            after_attach: false,
        };
        let thread = self.both.office.thread;
        let answer = self.tools.call(thread, context, name.to_owned(), arguments);
        let answer = soon(answer).await;
        let text = answer["content"][0]["text"].as_str().unwrap();
        let said = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
        (answer["isError"] == true, said)
    }

    async fn waits(&self) {
        let event = json!({"event": {"connector": "Tracker", "name": CREATED}});
        let (failed, said) = self.calls("wait", event).await;
        assert!(!failed, "{said}");
        assert_eq!(said["waiting_for"], json!(["ticket.created from Tracker"]));
    }

    fn ends(&self) -> Vec<WaitEnd> {
        let log = self.both.device.worker();
        let log = log.after(self.both.office.thread, 0, 1000).unwrap();
        let ends = log.into_iter().filter_map(|event| match event.kind {
            EventKind::WaitOver { end, .. } => Some(end),
            _ => None,
        });
        ends.collect()
    }

    fn times_told(&self, what: &str) -> usize {
        let told = self.both.runtime.delivered_to(self.both.office.thread);
        told.iter().filter(|text| text.contains(what)).count()
    }
}

#[tokio::test]
async fn an_event_reaches_the_agent_once_however_the_link_breaks() {
    for breaks in [
        LinkBreaks::Never,
        LinkBreaks::BeforeTheYes,
        LinkBreaks::BeforeTheReceipt,
    ] {
        let desk = Desk::new().await;
        let both = &desk.both;
        let mut link = both.links(breaks).await;
        desk.waits().await;
        both.runtime.finish(both.office.thread, "Name it");
        let shown = async || both.office.listed().summary.waits.len();
        meh_testing::until(shown, |waits| *waits == 1).await;
        let happens = || {
            desk.server.fire(CREATED, json!({"title": "It broke"}));
            both.office.polls_events();
        };
        match breaks {
            LinkBreaks::BeforeTheYes => {
                both.breaks_now.notify_one();
                soon(link).await.unwrap();
                happens();
                link = both.links(LinkBreaks::Never).await;
            }
            LinkBreaks::BeforeTheReceipt => {
                happens();
                soon(link).await.unwrap();
                assert!(both.office.has_undelivered_events(), "it doesn't know");
                link = both.links(LinkBreaks::Never).await;
            }
            _ => happens(),
        }
        meh_testing::until(async || desk.times_told("It broke"), |told| *told > 0).await;
        let is_settled = async || both.office.has_undelivered_events();
        meh_testing::until(is_settled, |has| !has).await;
        assert_eq!(desk.ends(), [WaitEnd::Happened], "{breaks:?}");
        desk.waits().await;
        both.office.polls_events();
        meh_testing::comes_to_rest().await;
        assert_eq!(desk.times_told("It broke"), 1, "{breaks:?}");
        link.abort();
    }
}

#[tokio::test]
async fn waiting_again_for_the_same_event_goes_on_with_one_wait() {
    let desk = Desk::new().await;
    let _link = desk.both.links(LinkBreaks::Never).await;
    desk.waits().await;
    desk.waits().await;
    let device = &desk.both.device;
    let waits = device.worker().summary(desk.both.office.thread);
    assert_eq!(waits.unwrap().waits.len(), 1);
    assert_eq!(desk.server.polls().len(), 1);
    assert_eq!(desk.ends(), [WaitEnd::Cancelled]);
}

#[tokio::test]
async fn an_agent_sees_which_events_it_can_wait_for() {
    let desk = Desk::new().await;
    let _link = desk.both.links(LinkBreaks::Never).await;
    desk.server.set(|its| {
        let mut pushed = polled_event("ticket.closed");
        pushed["delivery"] = json!(["webhook"]);
        its.events.push(pushed);
    });
    desk.waits().await;
    let (failed, listed) = desk.calls("event_list", json!({})).await;
    assert!(!failed, "{listed}");
    let events = listed["events"].as_array().unwrap();
    assert_eq!(events.len(), 1, "{listed}");
    assert_eq!(events[0]["name"], CREATED);
    assert!(events[0]["input_schema"].is_object());
    let (_, none) = desk
        .calls("event_list", json!({"name": "ticket.lost"}))
        .await;
    assert_eq!(none["events"], json!([]));
    let lost = json!({"event": {"connector": "Tracker", "name": "ticket.lost"}});
    let (failed, why) = desk.calls("wait", lost).await;
    assert!(
        failed && why.to_string().contains("event_list says"),
        "{why}"
    );
}
