use super::{
    delivery,
    polling::{arrived, has_access, is_busy, request, schedule},
};
use crate::{
    Gateway, Keep, Result, While,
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
    shared::ToolOwner,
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
    let target = gateway.with(|core| connectors::runs_there(&core.view(), worker, thread));
    Ok(list_in(gateway, target.map_err(RpcError::from)?).await)
}

pub async fn list_in(gateway: &Gateway, target: ThreadTarget) -> Vec<AvailableEvent> {
    let unlisted = gateway.with(|core| connectors::without_events_listed(&core.view(), target));
    let mut looking = JoinSet::new();
    for owner in unlisted {
        let gateway = gateway.clone();
        looking.spawn(async move { drop(connectors::list_events_again(&gateway, owner).await) });
    }
    looking.join_all().await;
    let all = gateway.with(|core| connectors::events_in(&core.view(), target));
    let all = all.into_iter().filter(|its| its.event.can_be_polled());
    let available = |its: ListedEvent| AvailableEvent {
        whose: its.whose,
        connector: its.connector,
        name: its.event.name,
        title: its.event.title,
        description: its.event.description,
        input_schema: its.event.input_schema,
    };
    all.map(available).collect()
}

pub(super) async fn listed_event(
    gateway: &Gateway,
    target: ThreadTarget,
    owner: ToolOwner,
    connector: &str,
    name: &str,
) -> Result<ListedEvent> {
    let find = || {
        gateway.with(|core| {
            let mut all = connectors::events_in(&core.view(), target).into_iter();
            all.find(|its| its.whose == owner && its.event.name == name)
        })
    };
    let mut found = find();
    if found.is_none() {
        let listed = connectors::list_events_again(gateway, owner).await;
        listed.map_err(|why| RpcError::from(why.message))?;
        found = find();
    }
    let found = found.ok_or_else(|| {
        RpcError::from(format!(
            "{connector} has no event called {name}. event_list says what there is"
        ))
    })?;
    match found.event.can_be_polled() {
        true => Ok(found),
        false => Err(RpcError::from(format!(
            "meh can't receive {name}: {connector} only sends it to a web address"
        ))
        .into()),
    }
}

async fn find_event(
    gateway: &Gateway,
    worker: DeviceId,
    asked: &SubscribeToEvent,
) -> Result<ListedEvent> {
    let connector = &asked.connector;
    let (target, owner) = gateway.with(|core| {
        let view = core.view();
        let target = connectors::runs_there(&view, worker, asked.thread)?;
        let owner = connectors::called(&view.index().state, target, connector);
        let owner = owner.ok_or_else(|| {
            RpcError::from(format!("this thread has no connector called {connector}"))
        })?;
        Ok::<_, RpcError>((target, owner))
    })?;
    listed_event(gateway, target, owner, connector, &asked.event).await
}

pub(super) fn as_arguments(asked: &Value) -> Result<Value> {
    let arguments = match asked {
        Value::Null => json!({}),
        its @ Value::Object(_) => canonical_json(its),
        _ => return Err(RpcError::from("arguments must be an object").into()),
    };
    match arguments.to_string().len() > MOST_ARGUMENTS {
        true => Err(RpcError::from("arguments can be 8 KB at most").into()),
        false => Ok(arguments),
    }
}

pub(super) async fn first_poll(
    gateway: &Gateway,
    subscribed: &Subscribed,
    known: Option<EventSubscriptionId>,
) -> Result<(Poll, PollResult)> {
    let owner = subscribed.owner;
    let (account, limited_until, resumed) = gateway.with(|core| {
        let view = core.view();
        let limited_until = view.mine::<State>().limited_until(owner, false);
        let account = connectors::event_account(&view, owner);
        let known = known.zip(account.as_ref().ok().cloned());
        let resumed = known.and_then(|(id, account)| events::of(&view).poll(id, account));
        (account, limited_until, resumed)
    });
    if limited_until > now_ms() {
        return Err(RpcError::from(BUSY).into());
    }
    let account = account.map_err(|why| RpcError::from(why.message))?;
    let poll = resumed.unwrap_or_else(|| Poll {
        owner,
        thread: subscribed.thread,
        name: subscribed.name.clone(),
        arguments: subscribed.arguments.clone(),
        account,
        cursor: None,
        has_dropped_cursor: false,
    });
    let page = connectors::poll_event(gateway, owner, poll.thread, &request(&poll)).await;
    if let Err(why) = page.as_ref()
        && is_busy(why)
    {
        let rests = why.retry_after.unwrap_or(BUSY_FOR).min(BUSY_AT_MOST);
        let until_ms = now_ms() + rests.as_millis() as u64;
        gateway.with(|core| {
            core.view()
                .mine_mut::<State>()
                .limit(owner, false, until_ms)
        });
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
        let is_requested = known.is_some_and(|id| book.is_requested(id, now_ms));
        if !is_requested && book.is_full(now_ms) {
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
                let is_newest = |(poll, _): &(Poll, PollResult)| {
                    known.is_none() || book.is_at(id, poll.cursor.as_ref())
                };
                if let Some((poll, page)) = first.filter(|_| !is_requested).filter(is_newest) {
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
    let arguments = as_arguments(&asked.arguments)?;
    let found = find_event(gateway, worker, &asked).await?;
    let subscribed = Subscribed {
        owner: found.whose,
        thread: Some(asked.thread),
        name: found.event.name.clone(),
        arguments,
    };
    let (joined, known, is_full) = gateway.with(|core| {
        let view = core.view();
        let (book, now_ms) = (events::of(&view), now_ms());
        let known = book.find(&subscribed);
        let works = known.filter(|id| book.is_requested(*id, now_ms) || !book.has_failed(*id));
        (
            book.with_wait(asked.thread, asked.wait),
            (known, works.is_some()),
            book.is_full(now_ms),
        )
    });
    let subscription = match (joined, known) {
        (Some(id), _) => id,
        (None, (Some(_), true)) => join(gateway, worker, &asked, subscribed, None)?,
        (None, _) if is_full => return Err(RpcError::from(TOO_MANY).into()),
        (None, (known, _)) => {
            let first = first_poll(gateway, &subscribed, known).await?;
            join(gateway, worker, &asked, subscribed, Some(first))?
        }
    };
    Ok(JoinedSubscription {
        subscription,
        event: found.event.display_name(),
        connector: found.connector,
    })
}
