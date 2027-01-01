use super::{
    delivery,
    polling::{arrived, has_access, is_busy, request, schedule},
};
use crate::{
    Gateway, Keep, Result, View, While,
    components::{
        connectors::{self, ListedEvent},
        events::{self, EventWait, Poll, State, Subscribed},
    },
    now_ms,
};
use meh_daemon_common::mcp::events::{PollResult, canonical_json};
use meh_link::{
    api::{
        events::{AvailableEvent, JoinedSubscription},
        worker_rpc::SubscribeToEvent,
    },
    rpc::RpcError,
};
use meh_proto::{
    id::{DeviceId, EventSubscriptionId, ThreadId},
    thread::ThreadTarget,
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::task::JoinSet;

const MOST_ARGUMENTS: usize = 8 * 1024;
const TOO_MANY: &str =
    "meh already listens for 50 events. Wait for some time instead, and look yourself";
const BUSY: &str = "that connector asked meh to call less often. Wait some minutes, and try again";
const BUSY_FOR: Duration = Duration::from_secs(30);
const BUSY_AT_MOST: Duration = Duration::from_secs(60 * 60);
const NO_ACCESS: &str = "this thread can't use that connector any more";

pub async fn list(
    gateway: &Gateway,
    worker: DeviceId,
    thread: ThreadId,
) -> Result<Vec<AvailableEvent>> {
    connectors::until_its_listed(gateway, thread).await;
    let unlisted = gateway.with(|core| {
        let view = core.view();
        let target = connectors::runs_there(&view, worker, thread)?;
        Ok::<_, RpcError>(connectors::without_events_listed(&view, target))
    });
    let mut looking = JoinSet::new();
    for owner in unlisted? {
        let gateway = gateway.clone();
        looking.spawn(async move { drop(connectors::list_events_again(&gateway, owner).await) });
    }
    looking.join_all().await;
    gateway.with(|core| {
        let view = core.view();
        let target = connectors::runs_there(&view, worker, thread).map_err(RpcError::from)?;
        let all = connectors::events_in(&view, target).into_iter();
        let all = all.filter(|its| its.event.can_be_polled());
        let available = |its: ListedEvent| AvailableEvent {
            connector: its.connector,
            name: its.event.name,
            title: its.event.title,
            description: its.event.description,
            input_schema: its.event.input_schema,
        };
        Ok(all.map(available).collect())
    })
}

fn find(view: &View, target: ThreadTarget, asked: &SubscribeToEvent) -> Option<ListedEvent> {
    let all = connectors::events_in(view, target).into_iter();
    let mut all = all.filter(|its| its.connector.eq_ignore_ascii_case(&asked.connector));
    all.find(|its| its.event.name == asked.event)
}

async fn find_event(
    gateway: &Gateway,
    worker: DeviceId,
    asked: &SubscribeToEvent,
) -> Result<ListedEvent> {
    let (event, connector) = (&asked.event, &asked.connector);
    let target = gateway.with(|core| connectors::runs_there(&core.view(), worker, asked.thread));
    let target = target.map_err(RpcError::from)?;
    let mut found = gateway.with(|core| find(&core.view(), target, asked));
    if found.is_none() {
        let owner =
            gateway.with(|core| connectors::called(&core.view().index().state, target, connector));
        let owner = owner.ok_or_else(|| {
            RpcError::from(format!("this thread has no connector called {connector}"))
        })?;
        let listed = connectors::list_events_again(gateway, owner).await;
        listed.map_err(|why| RpcError::from(why.message))?;
        found = gateway.with(|core| find(&core.view(), target, asked));
    }
    let found = found.ok_or_else(|| {
        RpcError::from(format!(
            "{connector} has no event called {event}. event_list says what there is"
        ))
    })?;
    match found.event.can_be_polled() {
        true => Ok(found),
        false => Err(RpcError::from(format!(
            "meh can't receive {event}: {connector} only sends it to a web address"
        ))
        .into()),
    }
}

fn arguments(asked: &SubscribeToEvent) -> Result<Value> {
    let arguments = match &asked.arguments {
        Value::Null => json!({}),
        its @ Value::Object(_) => canonical_json(its),
        _ => return Err(RpcError::from("arguments must be an object").into()),
    };
    match arguments.to_string().len() > MOST_ARGUMENTS {
        true => Err(RpcError::from("arguments can be 8 KB at most").into()),
        false => Ok(arguments),
    }
}

async fn first_poll(gateway: &Gateway, subscribed: &Subscribed) -> Result<(Poll, PollResult)> {
    let owner = subscribed.owner;
    let (account, limited_until) = gateway.with(|core| {
        let view = core.view();
        let limited_until = view.mine::<State>().limited_until(owner);
        (connectors::event_account(&view, owner), limited_until)
    });
    if limited_until > now_ms() {
        return Err(RpcError::from(BUSY).into());
    }
    let poll = Poll {
        owner,
        name: subscribed.name.clone(),
        arguments: subscribed.arguments.clone(),
        account: account.map_err(|why| RpcError::from(why.message))?,
        cursor: None,
        has_dropped_cursor: false,
    };
    let page = connectors::poll_event(gateway, owner, &request(&poll)).await;
    if let Err(why) = page.as_ref()
        && is_busy(why)
    {
        let rests = why.retry_after.unwrap_or(BUSY_FOR).min(BUSY_AT_MOST);
        let until_ms = now_ms() + rests.as_millis() as u64;
        gateway.with(|core| core.view().mine_mut::<State>().limit(owner, until_ms));
        return Err(RpcError::from(BUSY).into());
    }
    Ok((poll, page.map_err(|why| RpcError::from(why.message))?))
}

fn join(
    gateway: &Gateway,
    worker: DeviceId,
    asked: &SubscribeToEvent,
    subscribed: Subscribed,
    first: Option<(Poll, PollResult)>,
) -> Result<EventSubscriptionId> {
    gateway.with(|core| {
        let (thread, now_ms) = (asked.thread, now_ms());
        let view = core.view();
        connectors::runs_there(&view, worker, thread).map_err(RpcError::from)?;
        if !has_access(&view, subscribed.owner, thread) {
            return Err(RpcError::from(NO_ACCESS).into());
        }
        let book = events::of(&view);
        let known = book.find(&subscribed);
        if !known.is_some_and(|id| book.is_active(id, now_ms)) && book.is_full(now_ms) {
            return Err(RpcError::from(TOO_MANY).into());
        }
        let wait = EventWait {
            id: asked.wait,
            asked_ms: now_ms,
            until_ms: asked.until_ms,
            was_shown: false,
        };
        let id = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            events::edit(step, |book| {
                let id = book.subscribe(subscribed, thread, wait, now_ms);
                if let Some((poll, page)) = first.filter(|_| known.is_none()) {
                    book.receive(id, arrived(&poll, page), now_ms, |_| true);
                }
                id
            })
        })?;
        schedule(&mut core.view(), id);
        delivery::schedule(&mut core.view(), thread);
        Ok(id)
    })
}

pub async fn subscribe(
    gateway: &Gateway,
    worker: DeviceId,
    asked: SubscribeToEvent,
) -> Result<JoinedSubscription> {
    connectors::until_its_listed(gateway, asked.thread).await;
    let arguments = arguments(&asked)?;
    let found = find_event(gateway, worker, &asked).await?;
    let subscribed = Subscribed {
        owner: found.whose,
        name: found.event.name.clone(),
        arguments,
    };
    let (joined, known, is_full) = gateway.with(|core| {
        let view = core.view();
        let book = events::of(&view);
        (
            book.with_wait(asked.thread, asked.wait),
            book.find(&subscribed),
            book.is_full(now_ms()),
        )
    });
    let subscription = match (joined, known) {
        (Some(id), _) => id,
        (None, Some(_)) => join(gateway, worker, &asked, subscribed, None)?,
        (None, None) if is_full => return Err(RpcError::from(TOO_MANY).into()),
        (None, None) => {
            let first = first_poll(gateway, &subscribed).await?;
            join(gateway, worker, &asked, subscribed, Some(first))?
        }
    };
    Ok(JoinedSubscription {
        subscription,
        event: found.event.display_name(),
        connector: found.connector,
    })
}
