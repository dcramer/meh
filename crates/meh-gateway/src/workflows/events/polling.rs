use super::{automatic, automations as listening, delivery};
use crate::{
    Core, Gateway, Keep, Result, View, While,
    base::work::{Did, Every, Job, Next},
    components::{
        automations, connectors,
        events::{self, Arrived, MOST_EVENTS, Poll, State, Subscribed},
    },
    now_ms,
    workflows::automations::wake,
};
use meh_daemon_common::mcp::{
    Refusal,
    events::{NOT_FOUND, PollError, PollRequest, PollResult, RESOURCE_EXHAUSTED},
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
const LONGEST_REASON: usize = 500;
const NO_ACCESS: &str = "this thread can't use that connector any more";
const NOT_USED_THERE: &str = "the connector isn't used where this automation runs any more";
const SIGNED_OUT: &str = "meh is signed out of that connector";
const NOT_LET_IN: &str = "the connector doesn't let this account receive that event any more";
const EVENT_IS_GONE: &str = "the connector doesn't offer that event any more";
const EVENT_CHANGED: &str =
    "the connector changed that event, and doesn't take these arguments any more";

pub(super) fn request(poll: &Poll) -> PollRequest {
    PollRequest {
        name: poll.name.clone(),
        arguments: poll.arguments.clone(),
        cursor: poll.cursor.clone(),
        max_events: MOST_EVENTS,
    }
}

pub(super) fn arrived(poll: &Poll, page: PollResult) -> Arrived {
    Arrived {
        account: poll.account.clone(),
        sent_cursor: poll.cursor.is_some(),
        has_dropped_cursor: poll.has_dropped_cursor,
        page,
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
    let keys: BTreeSet<_> = all.iter().map(|id| job_key(*id)).collect();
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
    Poll(Box<Poll>),
    Rest(Next),
}

fn next(view: &View, id: EventSubscriptionId) -> Next {
    let (book, now_ms) = (events::of(view), now_ms());
    let Some(due_ms) = book.due_ms(id, now_ms) else {
        return Next::Never;
    };
    let owner = book.subscriptions[&id].owner;
    let is_automatic = !book.is_requested(id, now_ms);
    let limited_until = match book.is_active(id, now_ms) {
        true => view.mine::<State>().limited_until(owner, is_automatic),
        false => 0,
    };
    Next::At(due_ms.max(limited_until))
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

fn take_turn(core: &mut Core, id: EventSubscriptionId) -> Result<Turn> {
    let now_ms = now_ms();
    if !automatic::is_up_to_date(&core.view(), id) {
        automatic::follow_threads(core)?;
    }
    end_without_access(core, id, now_ms)?;
    let mut view = core.view();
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
    let account = connectors::event_account(&view, owner);
    match account.map(|account| book.poll(id, account)) {
        Ok(Some(poll)) => {
            let state = view.mine_mut::<State>();
            state.begin_poll(id, owner, is_automatic, now_ms + POLL_LIMIT_MS);
            Ok(Turn::Poll(Box::new(poll)))
        }
        Ok(None) => Ok(Turn::Rest(Next::Never)),
        Err(why) => {
            edit(core, |book| book.fail(id, None, now_ms))?;
            warn_of(&why);
            Ok(Turn::Rest(next(&core.view(), id)))
        }
    }
}

fn receive(
    gateway: &Gateway,
    id: EventSubscriptionId,
    poll: &Poll,
    page: PollResult,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let account = connectors::event_account(&view, poll.owner);
        if !account.is_ok_and(|its| its == poll.account) {
            return Ok(());
        }
        let allowed = threads_with_access(&view, id);
        let out = listening::without_access(&view, id)?;
        let arrived = arrived(poll, page);
        let subscribed = Subscribed {
            owner: poll.owner,
            thread: poll.thread,
            name: poll.name.clone(),
            arguments: poll.arguments.clone(),
        };
        let woken = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let received = events::edit(step, |book| {
                let has_access = |thread| allowed.contains(&thread);
                book.receive(id, arrived, now_ms(), has_access)
            })?;
            let mut woken = vec![];
            for (automation, outcome) in received {
                let is_in = !out.contains(&automation);
                if is_in && listening::listens(step, automation, &subscribed)? {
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
    })
}

fn warn_of(why: &Refusal) {
    tracing::warn!("exception.message" = %why.message, "couldn't poll a connector's events");
}

pub(super) fn is_busy(why: &Refusal) -> bool {
    why.code == RESOURCE_EXHAUSTED || why.retry_after.is_some()
}

fn back_off(gateway: &Gateway, id: EventSubscriptionId, poll: &Poll, why: Refusal) -> Result<()> {
    let now_ms = now_ms();
    let retry_after_ms = why.retry_after.map(|after| after.as_millis() as u64);
    warn_of(&why);
    let is_limited = is_busy(&why);
    gateway.with(|core| {
        edit(core, |book| {
            book.fail(id, retry_after_ms, now_ms);
        })?;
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
    poll: Poll,
    why: Refusal,
) -> Result<()> {
    let has_changed = PollError::of(&why) == PollError::ContractChanged;
    let listed = match connectors::list_events_again(gateway, poll.owner).await {
        Ok(listed) => listed,
        Err(why) => return back_off(gateway, id, &poll, why),
    };
    let event = listed.iter().find(|its| its.name == poll.name);
    if !event.is_some_and(|its| its.can_be_polled()) {
        return gateway.with(|core| end_for_long(core, id, EVENT_IS_GONE));
    }
    if why.code == NOT_FOUND {
        return end_if_still_not_found(gateway, id, &why);
    }
    if !has_changed {
        return back_off(gateway, id, &poll, why);
    }
    let anew = Poll {
        has_dropped_cursor: poll.has_dropped_cursor || poll.cursor.is_some(),
        cursor: None,
        ..poll
    };
    match connectors::poll_event(gateway, anew.owner, anew.thread, &request(&anew)).await {
        Ok(page) => receive(gateway, id, &anew, page),
        Err(why) => match PollError::of(&why) {
            PollError::Temporary => back_off(gateway, id, &anew, why),
            PollError::AccessLost => gateway.with(|core| end_for_long(core, id, NOT_LET_IN)),
            PollError::EventGone => gateway.with(|core| end_for_long(core, id, EVENT_IS_GONE)),
            PollError::ContractChanged => {
                gateway.with(|core| end_for_long(core, id, EVENT_CHANGED))
            }
        },
    }
}

async fn poll_page(gateway: &Gateway, id: EventSubscriptionId, poll: Poll) -> Result<()> {
    match connectors::poll_event(gateway, poll.owner, poll.thread, &request(&poll)).await {
        Ok(page) => receive(gateway, id, &poll, page),
        Err(why) => match PollError::of(&why) {
            PollError::Temporary => back_off(gateway, id, &poll, why),
            PollError::AccessLost => gateway.with(|core| end_for_long(core, id, NOT_LET_IN)),
            PollError::EventGone | PollError::ContractChanged => {
                resubscribe(gateway, id, poll, why).await
            }
        },
    }
}

pub(in crate::workflows) async fn poll(gateway: Gateway, id: EventSubscriptionId) -> Did {
    let poll = match gateway.with(|core| take_turn(core, id))? {
        Turn::Poll(poll) => *poll,
        Turn::Rest(next) => return Ok(next),
    };
    let polled = poll_page(&gateway, id, poll).await;
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().end_poll(id);
        if let Some(next) = view.mine::<State>().overdue_automatic(id, now_ms()) {
            schedule(&mut view, next);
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
