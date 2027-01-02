use super::{automatic, polling};
use crate::{
    Core, Gateway, GatewayError, Result, View,
    base::work::{Did, Failed, Next},
    components::{
        connectors,
        events::{self, State},
        threads::{is_thread_missing, schedule_job_after_hello},
    },
    now_ms,
    shared::{
        api::{Reached, where_it_runs},
        threads::Turned,
    },
};
use meh_link::{
    api::{
        GatewayRequest,
        background_jobs::{JobKey, JobKind},
        events::EventReceipt,
        gateway_rpc, thread_rpc,
    },
    rpc::{RpcErrorKind, read},
};
use meh_proto::{
    event::{Awaited, EventOutcome},
    id::{DeviceId, EventSubscriptionId, ThreadId, WaitId},
    thread::Summary,
};
use std::{collections::BTreeSet, time::Duration};

const ANSWERS_WITHIN: Duration = Duration::from_secs(30);
const ASKS_AGAIN_MS: u64 = 60 * 1000;
const LOST: &str = "meh lost track of it, so it may have happened already";

fn event_waits(summary: &Summary) -> BTreeSet<WaitId> {
    let waits = summary.waits.iter();
    let its = waits.filter(|wait| matches!(wait.what, Awaited::Event { .. }));
    its.map(|wait| wait.id).collect()
}

pub(super) fn schedule(view: &mut View, thread: ThreadId) {
    if let Ok(device) = where_it_runs(view, thread) {
        let key = JobKey::new(JobKind::EventDeliveries, thread.to_string());
        schedule_job_after_hello(view, key, device, move |gateway| deliver(gateway, thread));
    }
}

pub(super) fn schedule_ready(view: &mut View, id: EventSubscriptionId) {
    let all = events::of(view).listeners.iter();
    let ready = all.filter(|((its, _), listener)| *its == id && !listener.outcome.is_empty());
    let ready: Vec<_> = ready.map(|((_, thread), _)| *thread).collect();
    for thread in ready {
        schedule(view, thread);
    }
}

pub fn device_is_back(view: &mut View, device: DeviceId) {
    view.mine_mut::<State>().come_online(device, now_ms());
    let (index, book) = (view.index(), events::of(view));
    let here = index.threads.iter().filter(|(_, its)| its.worker == device);
    let waiting = here
        .filter(|(thread, its)| book.has_thread(**thread) || !event_waits(&its.summary).is_empty());
    let waiting: Vec<_> = waiting.map(|(thread, _)| *thread).collect();
    for thread in waiting {
        schedule(view, thread);
    }
}

pub fn threads_changed(core: &mut Core, all: &[Turned]) -> Result<()> {
    automatic::threads_changed(core, all)?;
    for its in all {
        let (thread, waits) = (its.thread, event_waits(&its.now.summary));
        let has_waits = events::of(&core.view()).has_waits(thread);
        if has_waits {
            polling::edit(core, |book| book.show(thread, &waits, now_ms()))?;
        }
        if has_waits || !waits.is_empty() {
            schedule(&mut core.view(), thread);
        }
    }
    Ok(())
}

struct Delivery {
    device: DeviceId,
    wait: WaitId,
    outcome: EventOutcome,
}

struct AutomaticDelivery {
    device: DeviceId,
    subscription: EventSubscriptionId,
    is_withdrawn: bool,
    command: thread_rpc::EventsArrived,
}

fn next_automatic_delivery(
    core: &mut Core,
    thread: ThreadId,
    sent: &BTreeSet<EventSubscriptionId>,
) -> Option<AutomaticDelivery> {
    let view = core.view();
    let listed = view.index().threads.get(&thread)?;
    let (book, state) = (events::of(&view), &view.index().state);
    let (subscription, outcome) = book.undelivered_automatic(thread, sent)?;
    let its = &book.subscriptions[&subscription];
    let listed_events = connectors::events_in(&view, listed.target).into_iter();
    let event = listed_events
        .filter(|event| event.whose == its.owner && event.event.name == its.name)
        .map(|event| event.event.display_name())
        .next();
    Some(AutomaticDelivery {
        device: listed.worker,
        subscription,
        is_withdrawn: outcome.ended.is_some(),
        command: thread_rpc::EventsArrived {
            subscription,
            connector: state.tool_owner_name(its.owner),
            event: event.unwrap_or_else(|| its.name.clone()),
            outcome,
        },
    })
}

fn online_ms(view: &View, device: DeviceId) -> Option<u64> {
    let since = view.mine::<State>().online_since(device);
    since.filter(|_| view.has_said_hello(device))
}

fn next_delivery(
    core: &mut Core,
    thread: ThreadId,
    sent: &BTreeSet<WaitId>,
) -> Result<Option<Delivery>> {
    let view = core.view();
    let Some(listed) = view.index().threads.get(&thread) else {
        return Ok(None);
    };
    let (device, book) = (listed.worker, events::of(&view));
    let lost = || {
        let waits = event_waits(&listed.summary);
        let mut waits = waits.into_iter().filter(|wait| !sent.contains(wait));
        let wait = waits.find(|wait| book.with_wait(thread, *wait).is_none())?;
        let ended = Some(LOST.to_owned());
        let outcome = EventOutcome {
            ended,
            ..EventOutcome::default()
        };
        Some((wait, outcome))
    };
    let found = book.undelivered(thread, sent).or_else(lost);
    Ok(found.map(|(wait, outcome)| Delivery {
        device,
        wait,
        outcome,
    }))
}

fn drop_orphans(core: &mut Core, thread: ThreadId) -> Result<Next> {
    let orphaned_ms = |view: &View| {
        let device = where_it_runs(view, thread).ok()?;
        let online_ms = online_ms(view, device);
        Some((online_ms, events::of(view).orphaned_ms(thread, online_ms)?))
    };
    let now_ms = now_ms();
    if let Some((online_ms, at_ms)) = orphaned_ms(&core.view())
        && at_ms <= now_ms
    {
        polling::edit(core, |book| book.drop_orphans(thread, online_ms, now_ms))?;
    }
    let next = orphaned_ms(&core.view());
    Ok(next.map_or(Next::Never, |(_, at_ms)| Next::At(at_ms)))
}

fn settle(core: &mut Core, thread: ThreadId, wait: WaitId, receipt: &EventReceipt) -> Result<()> {
    let id = events::of(&core.view()).with_wait(thread, wait);
    polling::edit(core, |book| {
        book.settle(thread, wait, receipt.taken.as_ref(), now_ms());
    })?;
    if let Some(id) = id {
        polling::schedule(&mut core.view(), id);
    }
    Ok(())
}

fn cant_take_it(error: &GatewayError) -> bool {
    matches!(error, GatewayError::Worker(why) if why.kind == RpcErrorKind::TooOld)
        || is_thread_missing(error)
}

fn tells(core: &mut Core, thread: ThreadId, id: EventSubscriptionId) -> Result<()> {
    polling::edit(core, |book| book.tells(thread, id))
}

async fn deliver_automatic(
    gateway: &Gateway,
    thread: ThreadId,
) -> std::result::Result<Option<Next>, Failed> {
    let mut sent = BTreeSet::new();
    while let Some(its) = gateway.with(|core| next_automatic_delivery(core, thread, &sent)) {
        let what: GatewayRequest = gateway_rpc::Thread::new(thread, its.command).into();
        if !its.is_withdrawn {
            sent.insert(its.subscription);
            gateway.with(|core| tells(core, thread, its.subscription))?;
        }
        let reached = gateway.reaches(None, its.device, what, ANSWERS_WITHIN);
        let receipt = match reached.await {
            Reached::Not => return Ok(Some(Next::Never)),
            Reached::Lost => return Ok(Some(Next::At(now_ms() + ASKS_AGAIN_MS))),
            Reached::Answered(Err(error)) if cant_take_it(&error) => {
                return Ok(Some(Next::Never));
            }
            Reached::Answered(Err(error)) => return Err(error.into()),
            Reached::Answered(Ok(receipt)) => read::<thread_rpc::EventsArrived>(receipt)?,
        };
        gateway.with(|core| {
            polling::edit(core, |book| {
                let taken = receipt.taken.as_ref();
                book.settle_automatic(thread, its.subscription, its.is_withdrawn, taken);
            })?;
            polling::schedule(&mut core.view(), its.subscription);
            Ok::<_, GatewayError>(())
        })?;
    }
    Ok(None)
}

pub(super) async fn deliver(gateway: Gateway, thread: ThreadId) -> Did {
    let mut sent = BTreeSet::new();
    gateway.with(|core| drop_orphans(core, thread))?;
    while let Some(its) = gateway.with(|core| next_delivery(core, thread, &sent))? {
        let Delivery {
            device,
            wait,
            outcome,
        } = its;
        let command = thread_rpc::EventHappened { wait, outcome };
        let what: GatewayRequest = gateway_rpc::Thread::new(thread, command).into();
        sent.insert(wait);
        let receipt = match gateway.reaches(None, device, what, ANSWERS_WITHIN).await {
            Reached::Not => return Ok(Next::Never),
            Reached::Lost => return Ok(Next::At(now_ms() + ASKS_AGAIN_MS)),
            Reached::Answered(Err(error)) if cant_take_it(&error) => return Ok(Next::Never),
            Reached::Answered(Err(error)) => return Err(error.into()),
            Reached::Answered(Ok(receipt)) => read::<thread_rpc::EventHappened>(receipt)?,
        };
        if !receipt.is_over {
            return Ok(Next::At(now_ms() + ASKS_AGAIN_MS));
        }
        gateway.with(|core| settle(core, thread, wait, &receipt))?;
    }
    if let Some(next) = deliver_automatic(&gateway, thread).await? {
        return Ok(next);
    }
    Ok(gateway.with(|core| drop_orphans(core, thread))?)
}
