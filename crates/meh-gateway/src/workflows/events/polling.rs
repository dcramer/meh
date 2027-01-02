use super::{
    automatic, automations as listening, delivery,
    webhooks::{self, Callback, CallbackState},
};
use crate::{
    Core, Gateway, Keep, Result, View, While,
    base::work::{Did, Every, Job, Next},
    components::{
        automations, connectors,
        events::{self, Arrived, Leased, MOST_EVENTS, Poll, State, Subscribed, WebhookNews},
    },
    now_ms,
    workflows::automations::wake,
};
use meh_daemon_common::{
    mcp::{
        Cause, Refusal,
        events::{NOT_FOUND, PollError, PollRequest, PollResult, RESOURCE_EXHAUSTED},
    },
    rpc,
};
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    shared::ToolOwner,
};
use meh_proto::{
    artifact::truncate_utf8_bytes,
    id::{EventSubscriptionId, ThreadId},
};
use std::{collections::BTreeSet, time::Duration};

const RUN_LIMIT: Duration = Duration::from_secs(10 * 60);
const POLL_LIMIT_MS: u64 = 5 * 60 * 1000;
const NO_ROOM_MS: u64 = 2 * 1000;
const NO_ROOM_FOR_AUTOMATIC_MS: u64 = 5 * 1000;
const CONNECTING_MS: u64 = 60 * 1000;
const LONGEST_REASON: usize = 500;
const NO_ACCESS: &str = "this thread can't use that connector any more";
const NOT_USED_THERE: &str = "the connector isn't used where this automation runs any more";
const SIGNED_OUT: &str = "meh is signed out of that connector";
const WRONG_ARGUMENTS: &str = "the connector doesn't accept these arguments for the event";
const NOT_LET_IN: &str = "the connector doesn't let this account receive that event any more";
const EVENT_IS_GONE: &str = "the connector doesn't offer that event any more";
const EVENT_CHANGED: &str =
    "the connector changed that event, and doesn't take these arguments any more";

pub(super) type LeasedPage = (PollResult, Option<Leased>);

pub(super) enum Received {
    Page(Arrived),
    Webhook(WebhookNews),
}

pub(super) async fn ask(
    gateway: &Gateway,
    poll: &Poll,
    callback: Option<&Callback>,
) -> std::result::Result<LeasedPage, Refusal> {
    if let Some(callback) = callback {
        return webhooks::subscribe(gateway, poll, callback).await;
    }
    let asked = PollRequest {
        name: poll.name.clone(),
        arguments: poll.arguments.clone(),
        cursor: poll.cursor.clone(),
        max_events: MOST_EVENTS,
    };
    let page = connectors::poll_event(gateway, poll.owner, poll.thread, &asked).await?;
    Ok((page, None))
}

pub(super) fn arrived(poll: &Poll, (page, lease): LeasedPage) -> Arrived {
    Arrived {
        account: poll.account.clone(),
        sent_cursor: poll.cursor.is_some(),
        has_dropped_cursor: poll.has_dropped_cursor,
        page,
        lease,
    }
}

pub(super) fn has_access(view: &View, owner: ToolOwner, thread: ThreadId) -> bool {
    let index = view.index();
    let listed = index.threads.get(&thread);
    listed.is_some_and(|its| connectors::serves_in(&index.state, its.target, owner))
}

fn job_key(id: EventSubscriptionId) -> JobKey {
    JobKey::new(JobKind::EventPolls, id.to_string())
}

pub(super) fn schedule(view: &mut View, id: EventSubscriptionId) {
    let key = job_key(id);
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: RUN_LIMIT,
        is_shown: false,
    };
    view.work(|work| {
        work.want(job, move |gateway, _| poll(gateway, id));
        work.again(&key);
    });
}

pub fn follow(view: &mut View) {
    let all: Vec<_> = events::of(view).subscriptions.keys().copied().collect();
    let mut keys: BTreeSet<_> = all.iter().map(|id| job_key(*id)).collect();
    keys.extend(view.mine::<State>().polling().map(job_key));
    keys.insert(webhooks::unsubscribe_key());
    for id in all {
        schedule(view, id);
    }
    view.work(|work| work.keep_only(JobKind::EventPolls, &keys));
}

pub(super) fn edit(core: &mut Core, change: impl FnOnce(&mut events::Book)) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        events::edit(step, change)
    })
}

fn settle(
    core: &mut Core,
    id: EventSubscriptionId,
    change: impl FnOnce(&mut events::Book),
) -> Result<()> {
    edit(core, change)?;
    delivery::schedule_ready(&mut core.view(), id);
    Ok(())
}

fn end(core: &mut Core, id: EventSubscriptionId, why: &str) -> Result<()> {
    let all: Vec<_> = events::of(&core.view()).automations_of(id).collect();
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        events::edit(step, |book| book.end(id, why, |_| true))?;
        listening::pause(step, &all, why)
    })?;
    delivery::schedule_ready(&mut core.view(), id);
    Ok(())
}

fn end_for_long(core: &mut Core, id: EventSubscriptionId, why: &str) -> Result<()> {
    end(core, id, why)?;
    match events::of(&core.view()).is_automatic(id) {
        true => edit(core, |book| book.rest(id, now_ms())),
        false => Ok(()),
    }
}

fn threads_with_access(view: &View, id: EventSubscriptionId) -> BTreeSet<ThreadId> {
    let book = events::of(view);
    let Some(owner) = book.subscriptions.get(&id).map(|its| its.owner) else {
        return BTreeSet::new();
    };
    let threads = book.listeners.keys().filter(|(its, _)| *its == id);
    let threads = threads.map(|(_, thread)| *thread);
    threads
        .filter(|thread| has_access(view, owner, *thread))
        .collect()
}

enum Turn {
    Poll(Box<Poll>, Option<Callback>),
    Rest(Next),
}

fn next(view: &View, id: EventSubscriptionId) -> Next {
    let (book, now_ms) = (events::of(view), now_ms());
    let Some(due_ms) = book.due_ms(id, now_ms) else {
        return Next::Never;
    };
    if !book.is_active(id, now_ms) {
        return Next::At(due_ms);
    }
    let due_ms = match webhooks::has_changed(view, id) {
        true => 0,
        false => due_ms,
    };
    let owner = book.subscriptions[&id].owner;
    let is_automatic = !book.is_requested(id, now_ms);
    Next::At(due_ms.max(view.mine::<State>().limited_until(owner, is_automatic)))
}

fn end_without_access(core: &mut Core, id: EventSubscriptionId, now_ms: u64) -> Result<()> {
    let view = core.view();
    let book = events::of(&view);
    let Some(its) = book.subscriptions.get(&id) else {
        return Ok(());
    };
    let paused = listening::without_access(&view, id)?;
    if !paused.is_empty() {
        return core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            listening::pause(step, &paused, NOT_USED_THERE)
        });
    }
    let allowed = threads_with_access(&view, id);
    if book.has_waiting(id, now_ms, |thread| !allowed.contains(&thread)) {
        let is_out = |thread| !allowed.contains(&thread);
        settle(core, id, |book| book.end(id, NO_ACCESS, is_out))
    } else if book.is_active(id, now_ms) && connectors::is_signed_out(&view, its.owner) {
        end_for_long(core, id, SIGNED_OUT)
    } else {
        Ok(())
    }
}

fn delivered_by_webhook(core: &mut Core, id: EventSubscriptionId, now_ms: u64) -> Result<bool> {
    let view = core.view();
    let book = events::of(&view);
    let (is_by_webhook, its) = (book.is_by_webhook(id), &book.subscriptions[&id]);
    let event = connectors::event_of(&view, its.owner, &its.name);
    let needs_webhooks = event.map_or(is_by_webhook, |its| webhooks::needs_webhooks(&its));
    if needs_webhooks != is_by_webhook {
        edit(core, |book| book.deliver_by(id, needs_webhooks, now_ms))?;
    }
    Ok(needs_webhooks)
}

fn rest_without_relay(
    core: &mut Core,
    id: EventSubscriptionId,
    why: &str,
    now_ms: u64,
) -> Result<Turn> {
    end(core, id, why)?;
    if events::of(&core.view()).is_automatic(id) {
        edit(core, |book| book.note_availability(id, true, now_ms))?;
    }
    Ok(Turn::Rest(next(&core.view(), id)))
}

fn take_turn(core: &mut Core, id: EventSubscriptionId) -> Result<Turn> {
    let now_ms = now_ms();
    if !automatic::is_up_to_date(&core.view(), id) {
        automatic::follow_threads(core)?;
    }
    end_without_access(core, id, now_ms)?;
    let view = core.view();
    let book = events::of(&view);
    let at = next(&view, id);
    if !matches!(at, Next::At(at_ms) if at_ms <= now_ms) {
        return Ok(Turn::Rest(at));
    }
    if !book.is_active(id, now_ms) {
        edit(core, |_| ())?;
        return Ok(Turn::Rest(next(&core.view(), id)));
    }
    let owner = book.subscriptions[&id].owner;
    let is_automatic = !book.is_requested(id, now_ms);
    if !view.mine::<State>().has_room(owner, is_automatic, now_ms) {
        let rests_ms = match is_automatic {
            true => NO_ROOM_FOR_AUTOMATIC_MS,
            false => NO_ROOM_MS,
        };
        return Ok(Turn::Rest(Next::At(now_ms + rests_ms)));
    }
    let subscribed = book.subscriptions[&id].asked();
    let is_by_webhook = delivered_by_webhook(core, id, now_ms)?;
    let view = core.view();
    if let Some(why) = webhooks::unavailable(&view).filter(|_| is_by_webhook) {
        return rest_without_relay(core, id, why, now_ms);
    }
    if events::of(&view)
        .webhook_of(id)
        .is_some_and(|its| its.was_unavailable)
    {
        edit(core, |book| book.note_availability(id, false, now_ms))?;
    }
    let view = core.view();
    let account = match connectors::event_account(&view, owner) {
        Ok(account) => account,
        Err(why) => {
            edit(core, |book| book.fail(id, None, now_ms))?;
            warn_of(&why);
            return Ok(Turn::Rest(next(&core.view(), id)));
        }
    };
    let callback = match is_by_webhook {
        false => None,
        true => match Callback::reserve(core, &subscribed, &account)? {
            CallbackState::Ready(callback) => Some(callback),
            CallbackState::Connecting => {
                return Ok(Turn::Rest(Next::At(now_ms + CONNECTING_MS)));
            }
            CallbackState::Unavailable(why) => {
                return rest_without_relay(core, id, why, now_ms);
            }
        },
    };
    let mut view = core.view();
    let url = callback.as_ref().map(Callback::url);
    let Some(poll) = events::of(&view).poll(id, account, url) else {
        return Ok(Turn::Rest(Next::Never));
    };
    let state = view.mine_mut::<State>();
    state.begin_poll(id, owner, is_automatic, now_ms + POLL_LIMIT_MS);
    Ok(Turn::Poll(Box::new(poll), callback))
}

pub(super) fn save_received(
    core: &mut Core,
    id: EventSubscriptionId,
    subscribed: &Subscribed,
    received: Received,
) -> Result<()> {
    let view = core.view();
    let allowed = threads_with_access(&view, id);
    let out = listening::without_access(&view, id)?;
    let woken = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        let received = events::edit(step, |book| {
            let has_access = |thread| allowed.contains(&thread);
            match received {
                Received::Page(arrived) => book.receive(id, arrived, now_ms(), has_access),
                Received::Webhook(news) => book.receive_webhook(id, news, now_ms(), has_access),
            }
        })?;
        let mut woken = vec![];
        for (automation, outcome) in received {
            let is_in = !out.contains(&automation);
            if is_in && listening::listens(step, automation, subscribed)? {
                automations::receive_events(step, automation, outcome)?;
                woken.push(automation);
            }
        }
        Ok(woken)
    })?;
    let mut view = core.view();
    delivery::schedule_ready(&mut view, id);
    for automation in woken {
        wake(&mut view, automation);
    }
    Ok(())
}

fn receive(
    gateway: &Gateway,
    id: EventSubscriptionId,
    poll: &Poll,
    page: LeasedPage,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let account = connectors::event_account(&view, poll.owner);
        if !account.is_ok_and(|its| its == poll.account) {
            return Ok(());
        }
        let arrived = arrived(poll, page);
        save_received(core, id, &poll.asked(), Received::Page(arrived))
    })
}

fn warn_of(why: &Refusal) {
    tracing::warn!("exception.message" = %why.message, "couldn't poll a connector's events");
}

pub(super) fn is_busy(why: &Refusal) -> bool {
    why.code == RESOURCE_EXHAUSTED || why.retry_after.is_some()
}

fn is_refused(why: &Refusal) -> bool {
    let is_an_answer = matches!(why.cause, Cause::Answered | Cause::Other);
    is_an_answer && why.code != rpc::INTERNAL && !is_busy(why)
}

fn not_accepted(why: &Refusal) -> String {
    let refused = "the connector didn't accept the event subscription";
    match truncate_utf8_bytes(why.message.trim(), LONGEST_REASON) {
        "" => refused.to_owned(),
        said => format!("{refused}: {said}"),
    }
}

fn contract_changed(view: &View, id: EventSubscriptionId, why: &Refusal) -> String {
    let webhook = events::of(view).webhook_of(id);
    match webhook.is_none_or(|its| its.was_accepted) {
        true => EVENT_CHANGED.to_owned(),
        false if why.code == rpc::INVALID_PARAMS => WRONG_ARGUMENTS.to_owned(),
        false => not_accepted(why),
    }
}

fn back_off(gateway: &Gateway, id: EventSubscriptionId, poll: &Poll, why: Refusal) -> Result<()> {
    let now_ms = now_ms();
    let retry_after_ms = why.retry_after.map(|after| after.as_millis() as u64);
    warn_of(&why);
    let is_limited = is_busy(&why);
    gateway.with(|core| {
        let mut is_over = false;
        edit(core, |book| match is_refused(&why) {
            true => is_over = book.fail_as_refused(id, now_ms),
            false => book.fail(id, retry_after_ms, now_ms),
        })?;
        if is_over {
            return end_for_long(core, id, &not_accepted(&why));
        }
        let mut view = core.view();
        let is_automatic = view.mine::<State>().began_as_automatic(id);
        let its = events::of(&view).subscriptions.get(&id);
        let next_ms = its.map(|its| its.progress.next_ms);
        if let Some(next_ms) = next_ms.filter(|_| is_limited) {
            view.mine_mut::<State>()
                .limit(poll.owner, is_automatic, next_ms);
        }
        Ok(())
    })
}

fn end_if_still_not_found(gateway: &Gateway, id: EventSubscriptionId, why: &Refusal) -> Result<()> {
    warn_of(why);
    let said = truncate_utf8_bytes(why.message.trim(), LONGEST_REASON);
    let reason = format!("the connector can't find what it was asked to watch: {said}");
    gateway.with(|core| {
        let mut is_over = false;
        edit(core, |book| is_over = book.fail_as_not_found(id, now_ms()))?;
        match is_over {
            true => end(core, id, &reason),
            false => Ok(()),
        }
    })
}

async fn resubscribe(
    gateway: &Gateway,
    id: EventSubscriptionId,
    (poll, callback): (Poll, Option<&Callback>),
    why: Refusal,
) -> Result<()> {
    let has_changed = PollError::of(&why) == PollError::ContractChanged;
    let listed = match connectors::list_events_again(gateway, poll.owner).await {
        Ok(listed) => listed,
        Err(why) => return back_off(gateway, id, &poll, why),
    };
    let event = listed.iter().find(|its| its.name == poll.name);
    let Some(event) = event.filter(|its| its.can_be_polled() || its.has_webhooks()) else {
        return gateway.with(|core| end_for_long(core, id, EVENT_IS_GONE));
    };
    let needs_webhooks = webhooks::needs_webhooks(event);
    if needs_webhooks != callback.is_some() {
        let change = |book: &mut events::Book| book.deliver_by(id, needs_webhooks, now_ms());
        return gateway.with(|core| edit(core, change));
    }
    if why.code == NOT_FOUND {
        return end_if_still_not_found(gateway, id, &why);
    }
    if !has_changed {
        return back_off(gateway, id, &poll, why);
    }
    gateway.with(|core| webhooks::end_subscribe(core, &poll.asked(), None));
    let anew = Poll {
        has_dropped_cursor: poll.has_dropped_cursor || poll.cursor.is_some(),
        cursor: None,
        ..poll
    };
    match ask(gateway, &anew, callback).await {
        Ok(page) => receive(gateway, id, &anew, page),
        Err(why) => match PollError::of(&why) {
            PollError::Temporary => back_off(gateway, id, &anew, why),
            PollError::AccessLost => gateway.with(|core| end_for_long(core, id, NOT_LET_IN)),
            PollError::EventGone => gateway.with(|core| end_for_long(core, id, EVENT_IS_GONE)),
            PollError::ContractChanged => gateway.with(|core| {
                let why = contract_changed(&core.view(), id, &why);
                end_for_long(core, id, &why)
            }),
        },
    }
}

async fn poll_page(
    gateway: &Gateway,
    id: EventSubscriptionId,
    poll: Poll,
    callback: Option<&Callback>,
) -> Result<()> {
    match ask(gateway, &poll, callback).await {
        Ok(page) => receive(gateway, id, &poll, page),
        Err(why) => match PollError::of(&why) {
            PollError::Temporary => back_off(gateway, id, &poll, why),
            PollError::AccessLost => gateway.with(|core| end_for_long(core, id, NOT_LET_IN)),
            PollError::EventGone | PollError::ContractChanged => {
                resubscribe(gateway, id, (poll, callback), why).await
            }
        },
    }
}

pub(in crate::workflows) async fn poll(gateway: Gateway, id: EventSubscriptionId) -> Did {
    let (poll, callback) = match gateway.with(|core| take_turn(core, id))? {
        Turn::Poll(poll, callback) => (poll, callback),
        Turn::Rest(next) => return Ok(next),
    };
    let subscribed = poll.asked();
    let polled = poll_page(&gateway, id, *poll, callback.as_ref()).await;
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().end_poll(id);
        let has_relay = view
            .mine::<crate::components::webhooks::State>()
            .is_connected();
        let overdue = view
            .mine::<State>()
            .overdue_automatic(id, has_relay, now_ms());
        if let Some(next) = overdue {
            schedule(&mut view, next);
        }
        if let Some(callback) = callback {
            let url = callback.url().to_owned();
            webhooks::end_subscribe(core, &subscribed, Some(url));
        }
    });
    polled?;
    Ok(gateway.with(|core| next(&core.view(), id)))
}

#[cfg(any(test, feature = "test"))]
pub fn poll_now(gateway: &Gateway) {
    let polls = gateway.with(|core| {
        edit(core, |book| {
            for its in book.subscriptions.values_mut() {
                its.progress.next_ms = 0;
            }
        })?;
        follow(&mut core.view());
        Ok::<_, crate::GatewayError>(())
    });
    polls.unwrap();
}
