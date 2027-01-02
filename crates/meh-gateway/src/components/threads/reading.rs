use super::{State, store};
use crate::log_error;
use crate::{
    Gateway, GatewayError, Keep, Result, Step, While,
    shared::{access::Caller, api::asks_about, legacy_chats},
};
use meh_link::{
    api::{
        TurnPage, gateway_rpc,
        threads::{
            EventList, FindInThread, FoundInThread, GetThread, ListEvents, ListThings, ListThreads,
            ListTurns, ListedThread, ReadTrail, ReadTurn, SearchTitles, ThingPage, ThreadList,
            ThreadsFound,
        },
    },
    rpc::{RpcError, RpcErrorKind},
    thread_search::{titles, with_those_above},
};
use meh_proto::{
    compact_events::Turn, id::ThreadId, step_summary::summarize_steps, thread::ActivityLog,
};
use std::{
    collections::BTreeMap,
    ops::Bound::{Excluded, Unbounded},
};

pub const PAGE: usize = 200;
const TURNS: usize = 20;
const MOST_TURNS: usize = 100;
const TRAILS_DROPPED_AT_ONCE: usize = 200;

pub fn turns_at_once(asked: usize) -> usize {
    asked.clamp(1, MOST_TURNS)
}

pub async fn list_threads(
    gateway: Gateway,
    _: Caller,
    mut asked: ListThreads,
) -> Result<ThreadList> {
    let most = asked.limit.unwrap_or(PAGE).clamp(1, PAGE);
    let after = asked.after.map_or(Unbounded, Excluded::<ThreadId>);
    let mut items: Vec<_> = gateway.with(|core| {
        let view = core.view();
        legacy_chats::resolve_targets(&view, &mut asked);
        let only = asked.target();
        let all = view.index().threads.range((after, Unbounded));
        let wanted = all.filter(|(_, listed)| {
            let is_in_it = only.is_none_or(|only| listed.target == only);
            let is_shown =
                listed.target.is_shown_if(asked.knows_spaces) && !listed.is_hidden_automation();
            is_shown && is_in_it && listed.summary.archived.is_some() == asked.archived
        });
        let item = |(thread, listed): (&ThreadId, &_)| ListedThread {
            thread: *thread,
            listed: Clone::clone(listed),
        };
        wanted.map(item).take(most + 1).collect()
    });
    let has_more = items.len() > most;
    items.truncate(most);
    let next = items.last().filter(|_| has_more).map(|last| last.thread);
    legacy_chats::reply_as_known(asked.knows_chats, &mut items);
    Ok(ThreadList { items, next })
}

pub async fn get_thread(
    gateway: Gateway,
    caller: Caller,
    asked: GetThread,
) -> Result<ThreadsFound> {
    let client = caller.device();
    let threads = gateway.with(|core| {
        let mut threads = core.view().asks_for(client, asked.thread);
        threads.retain(|_, its| its.target.is_shown_if(asked.knows_spaces));
        legacy_chats::reply_as_known(asked.knows_chats, &mut threads);
        threads
    });
    match threads.is_empty() {
        true => Err(GatewayError::NoThread),
        false => Ok(ThreadsFound { threads }),
    }
}

pub async fn search_titles(
    gateway: Gateway,
    _: Caller,
    mut asked: SearchTitles,
) -> Result<ThreadsFound> {
    Ok(gateway.with(|core| {
        let view = core.view();
        legacy_chats::resolve_targets(&view, &mut asked);
        let found = titles(view.index(), &asked);
        let mut threads = with_those_above(&view.index().threads, found);
        threads.retain(|_, its| {
            its.target.is_shown_if(asked.knows_spaces) && !its.is_hidden_automation()
        });
        legacy_chats::reply_as_known(asked.knows_chats, &mut threads);
        ThreadsFound { threads }
    }))
}

pub async fn list_turns(gateway: Gateway, caller: Caller, asked: ListTurns) -> Result<TurnPage> {
    let ListTurns {
        thread,
        before,
        limit,
        widgets: _,
    } = asked;
    let limit = turns_at_once(limit.unwrap_or(TURNS));
    let turns = gateway_rpc::Turns {
        thread,
        before,
        limit,
    };
    asks_about(&gateway, &caller, thread, turns).await
}

pub async fn read_turn(gateway: Gateway, caller: Caller, asked: ReadTurn) -> Result<Turn> {
    let ReadTurn { thread, seq: at } = asked;
    let turn = asks_about(&gateway, &caller, thread, gateway_rpc::Turn { thread, at }).await?;
    let gone = || RpcError::new(RpcErrorKind::Gone, "that turn isn't there anymore");
    Ok(turn.ok_or_else(gone)?)
}

pub fn keeps_trail(step: &mut Step, thread: ThreadId, trail: &ActivityLog) -> Result<()> {
    if store::put_trail(step.tx(), thread, trail)? {
        let seq = trail.seq;
        step.change(move |state: &mut State| state.trails.saved(thread, seq));
    }
    Ok(())
}

pub fn drop_old_trails(step: &mut Step) -> Result<bool> {
    let all = store::with_a_trail(step.tx())?.into_iter();
    let old = all.filter(|thread| !step.is_listed(*thread));
    let old: Vec<_> = old.take(TRAILS_DROPPED_AT_ONCE).collect();
    for thread in &old {
        store::drop_trail(step.tx(), *thread)?;
    }
    let gone = old.clone();
    step.change(move |state: &mut State| state.trails.removed(&gone));
    Ok(old.len() == TRAILS_DROPPED_AT_ONCE)
}

pub async fn read_trail(gateway: Gateway, caller: Caller, asked: ReadTrail) -> Result<ActivityLog> {
    let thread = asked.thread;
    let (kept, newest) = gateway.with(|core| {
        let view = core.view();
        let listed = view.index().threads.get(&thread);
        let newest = listed.ok_or(GatewayError::NoThread)?.summary.seq;
        Result::Ok((view.read(|db| store::trail(db, thread))?, newest))
    })?;
    if let Some(kept) = kept.as_ref().filter(|kept| kept.is_whole(newest)) {
        return Ok(kept.clone());
    }
    match asks_about(&gateway, &caller, thread, gateway_rpc::Trail { thread }).await {
        Err(error) if matches!(error, GatewayError::Worker(_)) || error.is_off() => {
            kept.ok_or(error)
        }
        Ok(now) => {
            if kept.is_none_or(|kept| kept.seq < now.seq) {
                let kept = gateway.with(|core| match core.view().is_listed(thread) {
                    true => core.save(While::ItsTheGateway, Keep::Soon, |step| {
                        keeps_trail(step, thread, &now)
                    }),
                    false => Ok(()),
                });
                log_error("couldn't keep the trail of a thread", kept);
            }
            Ok(now)
        }
        failed => failed,
    }
}

pub async fn list_things(gateway: Gateway, caller: Caller, asked: ListThings) -> Result<ThingPage> {
    let ListThings {
        thread,
        words,
        before,
        limit,
    } = asked;
    let things = gateway_rpc::Things {
        thread,
        words,
        before,
        limit: limit.unwrap_or(ListThings::MOST).clamp(1, ListThings::MOST),
    };
    asks_about(&gateway, &caller, thread, things).await
}

pub async fn find_in_thread(
    gateway: Gateway,
    caller: Caller,
    asked: FindInThread,
) -> Result<FoundInThread> {
    let FindInThread {
        thread,
        words,
        after,
    } = asked;
    let find = gateway_rpc::FindInThread {
        thread,
        words,
        after,
    };
    asks_about(&gateway, &caller, thread, find).await
}

pub async fn list_events(gateway: Gateway, caller: Caller, asked: ListEvents) -> Result<EventList> {
    let ListEvents {
        thread,
        after,
        limit,
        whole,
        widgets: _,
    } = asked;
    let limit = match whole {
        true => 1,
        false => limit.unwrap_or(PAGE).clamp(1, PAGE),
    };
    let read = gateway_rpc::Read {
        thread,
        after,
        limit,
        brief: !whole,
    };
    let page = asks_about(&gateway, &caller, thread, read).await?;
    let is_full = page.len() >= limit;
    let next = page.last().filter(|_| is_full).map(|last| last.seq);
    let items = if whole { page } else { summarize_steps(page) };
    Ok(EventList {
        items,
        next,
        widgets: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests;
