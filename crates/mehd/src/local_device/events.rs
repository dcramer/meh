use super::LocalDevice;
use crate::{
    panels::extension::not_from_the_gateway,
    worker::{ArrivedEvents, WorkerError},
};
use meh_link::{
    api::{
        events::{AvailableEvent, EventReceipt},
        thread_rpc::EventsArrived,
        worker_rpc,
    },
    rpc::RpcError,
};
use meh_proto::{
    event::{Awaited, EventOutcome},
    id::{ThreadId, WaitId},
};
use meh_thread::ExternalUpdate;
use serde::Deserialize;
use serde_json::{Value, json};

const LARGEST_LIST: usize = 24 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventFilter {
    connector: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AwaitedEvent {
    connector: String,
    name: String,
    #[serde(default)]
    arguments: Value,
}

fn without_schema(event: &AvailableEvent) -> AvailableEvent {
    AvailableEvent {
        input_schema: Value::Null,
        ..event.clone()
    }
}

fn listing(events: &[AvailableEvent]) -> Value {
    let whole = json!({"events": events});
    if whole.to_string().len() <= LARGEST_LIST {
        return whole;
    }
    let mut shown: Vec<_> = events.iter().map(without_schema).collect();
    while json!(shown).to_string().len() > LARGEST_LIST {
        shown.truncate(shown.len() / 2);
    }
    json!({
        "events": shown,
        "omitted": events.len() - shown.len(),
        "next": "call event_list with connector and name to see an event's input_schema",
    })
}

impl LocalDevice {
    pub async fn list_events(
        &self,
        thread: ThreadId,
        filter: EventFilter,
    ) -> Result<Value, RpcError> {
        let asked = worker_rpc::ListEvents { thread };
        let mut all = self.ask(asked).await.map_err(not_from_the_gateway)?;
        let EventFilter { connector, name } = filter;
        all.retain(|its| {
            let is_its = |of: &String| its.connector.eq_ignore_ascii_case(of);
            connector.as_ref().is_none_or(is_its) && name.as_ref().is_none_or(|of| its.name == *of)
        });
        Ok(listing(&all))
    }

    pub(super) async fn subscribe_to_event(
        &self,
        thread: ThreadId,
        wait: WaitId,
        until_ms: u64,
        event: AwaitedEvent,
    ) -> Result<(Awaited, String), RpcError> {
        let asked = worker_rpc::SubscribeToEvent {
            thread,
            wait,
            until_ms,
            connector: event.connector,
            event: event.name,
            arguments: event.arguments,
        };
        let joined = self.ask_with_retry(asked).await;
        let joined = joined.map_err(not_from_the_gateway)?;
        let text = format!("{} from {}", joined.event, joined.connector);
        let what = Awaited::Event {
            connector: joined.connector,
            event: joined.event,
            subscription: joined.subscription,
        };
        Ok((what, text))
    }

    pub(super) async fn take_event(
        &self,
        thread: ThreadId,
        wait: WaitId,
        outcome: EventOutcome,
    ) -> Result<EventReceipt, WorkerError> {
        let worker = self.worker();
        let fact = ExternalUpdate::EventHappened { wait, outcome };
        worker.know(thread, fact).await?;
        let waits = worker.summary(thread)?.waits;
        Ok(EventReceipt {
            is_over: waits.iter().all(|its| its.id != wait),
            taken: worker.look_up(|reads| reads.taken_outcome(thread, wait))?,
        })
    }

    pub(super) async fn take_events(
        &self,
        thread: ThreadId,
        arrived: EventsArrived,
    ) -> Result<EventReceipt, WorkerError> {
        let EventsArrived {
            subscription,
            connector,
            event,
            outcome,
        } = arrived;
        let taken = Some(outcome.taken());
        let arrived = ArrivedEvents {
            subscription,
            connector,
            event,
            outcome,
        };
        self.worker().take_events(thread, arrived).await?;
        Ok(EventReceipt {
            is_over: true,
            taken,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(at: usize, schema: Value) -> AvailableEvent {
        AvailableEvent {
            whose: meh_proto::id::ConnectorId::made_at(1).into(),
            connector: "Tracker".into(),
            name: format!("event-{at}"),
            title: None,
            description: Some("d".repeat(100)),
            input_schema: schema,
        }
    }

    #[test]
    fn a_long_list_leaves_out_schemas_first_and_says_what_else_it_lacks() {
        let schema = json!({"type": "object", "about": "s".repeat(900)});
        let few = [event(1, schema.clone())];
        assert_eq!(listing(&few)["events"][0]["input_schema"], schema);
        let some: Vec<_> = (0..40).map(|at| event(at, schema.clone())).collect();
        let listed = listing(&some);
        assert_eq!(listed["events"].as_array().unwrap().len(), 40);
        assert_eq!(listed["omitted"], 0);
        assert!(listed["events"][0].get("input_schema").is_none());
        let many: Vec<_> = (0..1000).map(|at| event(at, Value::Null)).collect();
        let listed = listing(&many);
        let shown = listed["events"].as_array().unwrap().len();
        assert_eq!(listed["omitted"], 1000 - shown);
        assert!(shown > 50 && listed.to_string().len() < LARGEST_LIST + 200);
    }
}
