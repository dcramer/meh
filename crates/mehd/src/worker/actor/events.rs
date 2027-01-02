use super::Actor;
use crate::{
    now_ms,
    store::{
        Change,
        inbox::{Body, EVENTS, Id, Item, ItemChange, NewItem},
    },
    worker::{ArrivedEvents, Result},
};
use meh_automations::events::add_events;
use meh_proto::{event::EventOutcome, id::EventSubscriptionId};
use sha2::{Digest, Sha256};

fn item_id(arrived: &ArrivedEvents) -> String {
    let taken = serde_json::to_vec(&arrived.outcome.taken()).unwrap_or_default();
    let digest = Sha256::digest(taken);
    let hash: String = digest[..16].iter().map(|it| format!("{it:02x}")).collect();
    format!("{EVENTS}:{}:{hash}", arrived.subscription)
}

pub(super) fn are_all_events(items: &[Item]) -> bool {
    let mut all = items.iter();
    !items.is_empty() && all.all(|item| item.arrived_ms().is_some())
}

pub(super) fn shown(body: &Body) -> Option<String> {
    let Body::Events {
        connector,
        event,
        outcome,
        ..
    } = body
    else {
        return None;
    };
    Some(match outcome.events.len() as u64 + outcome.omitted {
        1 => format!("{connector} sent {event}."),
        times => format!("{connector} sent {event} {times} times."),
    })
}

impl Actor {
    pub(super) fn take_events(&mut self, arrived: ArrivedEvents) -> Result<()> {
        if arrived.outcome.says_only_that_it_ended() {
            return self.withdraw_events(arrived.subscription);
        }
        let (thread, id) = (self.thread, item_id(&arrived));
        let store = &self.shared.store;
        let is_known = store.with(|store| store.has_item(thread, &id))?;
        if is_known || self.summary.archived.is_some() {
            return Ok(());
        }
        let ArrivedEvents {
            subscription,
            connector,
            event,
            outcome: new,
        } = arrived;
        let (mut outcome, mut arrived_ms) = (EventOutcome::default(), now_ms());
        let mut replaced = vec![];
        for item in store.with(|store| store.waiting(thread))? {
            if item.event.is_none()
                && !item.is_doubtful
                && let Body::Events {
                    subscription: its,
                    outcome: waiting,
                    arrived_ms: since_ms,
                    ..
                } = item.body
                && its == subscription
            {
                replaced.push(item.id);
                add_events(&mut outcome, waiting);
                arrived_ms = arrived_ms.min(since_ms);
            }
        }
        add_events(&mut outcome, new);
        let body = Body::Events {
            subscription,
            connector,
            event,
            outcome,
            arrived_ms,
        };
        let item = NewItem {
            id: Id::Is(id),
            body,
            starts: true,
        };
        self.commit(Change {
            items: vec![
                ItemChange::Withdraw(replaced),
                ItemChange::Put {
                    item,
                    shown_by: None,
                },
            ],
            ..Change::default()
        })
    }

    fn withdraw_events(&mut self, subscription: EventSubscriptionId) -> Result<()> {
        let waiting = self.pending_inbox_items()?.into_iter();
        let its = waiting.filter(|item| {
            let Body::Events {
                subscription: its, ..
            } = &item.body
            else {
                return false;
            };
            *its == subscription
        });
        self.commit(Change {
            items: vec![ItemChange::Withdraw(its.map(|item| item.id).collect())],
            ..Change::default()
        })
    }

    pub(super) fn holds_events_until(&self, waiting: &[Item]) -> Option<u64> {
        let now_ms = now_ms();
        let all = waiting.iter();
        let times = all.filter_map(|item| item.wakes_at_ms(&self.local, now_ms));
        times.filter(|at| *at > now_ms).min()
    }
}
