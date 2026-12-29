use super::{Book, Knows, Parents, time};
use crate::{
    Gateway, Result, View, now_ms,
    shared::{access::Caller, api::Routes},
};
use meh_link::{
    api::{
        activity::{Activity, GetActivity},
        usage::{Below, GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
    },
    legacy_chats::{Retarget as _, as_chat_in, as_project},
};
use std::{collections::BTreeSet, iter::once};

pub fn routes() -> Routes {
    Routes::default()
        .on(get_activity)
        .on(get_usage)
        .on(get_thread_usage)
}

fn book(view: &View) -> Book {
    view.mine::<Book>().clone()
}

fn parents(view: &View) -> Parents {
    let threads = view.index().threads.iter();
    threads.map(|(id, its)| (*id, its.summary.parent)).collect()
}

pub async fn get_activity(gateway: Gateway, _: Caller, mut asked: GetActivity) -> Result<Activity> {
    let (book, knows) = gateway.with(|core| {
        let view = core.view();
        asked.retarget(&as_chat_in(&view.index().state.chat_ids()));
        let parents = parents(&view);
        let state = &view.index().state;
        let ids = state.profiles.keys();
        let same_key = ids.map(|id| (*id, state.with_the_same_key(*id))).collect();
        (book(&view), Knows { parents, same_key })
    });
    let mut found = book.activity(&asked, &knows)?;
    gateway.with(|core| {
        let view = core.view();
        let (index, state) = (view.index(), &view.index().state);
        for part in &mut found.projects {
            part.name = state.projects.get(&part.id).map(|its| its.name.clone());
        }
        for part in &mut found.chats {
            part.name = state.chats.get(&part.id).map(|its| its.name());
        }
        for part in &mut found.profiles {
            part.name = state.profiles.get(&part.id).map(|its| its.name.clone());
        }
        for part in &mut found.devices {
            part.name = state.devices.get(&part.id).map(|its| its.name.clone());
        }
        for part in &mut found.threads {
            let listed = index.threads.get(&part.id);
            part.name = listed.map(|listed| listed.summary.title.clone());
        }
    });
    if !asked.knows_chats {
        found.chats_to_projects();
    }
    Ok(found)
}

pub async fn get_usage(gateway: Gateway, _: Caller, asked: GetUsage) -> Result<UsageKept> {
    let book = gateway.with(|core| book(&core.view()));
    let mut used = book.used(asked.since.starts())?;
    used.retain(|used| used.target.is_shown_if(asked.knows_spaces));
    if !asked.knows_chats {
        used.retarget(&as_project);
    }
    let threads: BTreeSet<_> = used.iter().map(|used| used.thread).collect();
    let titles = gateway.with(|core| {
        let view = core.view();
        let all = &view.index().threads;
        let title = |id| Some((id, all.get(&id)?.summary.title.clone()));
        threads.into_iter().filter_map(title).collect()
    });
    Ok(UsageKept {
        used,
        titles,
        devices: book.devices()?,
        readings: book.readings(asked.since.first())?,
    })
}

pub async fn get_thread_usage(
    gateway: Gateway,
    _: Caller,
    asked: GetThreadUsage,
) -> Result<ThreadUsed> {
    let GetThreadUsage { thread } = asked;
    let (book, parents) = gateway.with(|core| {
        let view = core.view();
        (book(&view), parents(&view))
    });
    let below = book.below(thread, &parents)?;
    let family: Vec<_> = once(thread).chain(below.iter().copied()).collect();
    let (turns, below) = (book.turns(thread)?, book.by_thread(&below)?);
    let by_profile = book.by_profile(&family)?;
    let past = book.past_turns(&family)?;
    let (below, time) = gateway.with(|core| {
        let view = core.view();
        let title = |thread| {
            let listed = view.index().threads.get(&thread)?;
            Some(listed.summary.title.clone())
        };
        let named = |(thread, usage)| Below {
            thread,
            title: title(thread),
            usage,
        };
        let time = time::spent(&view.index().threads, thread, &past, now_ms());
        (below.into_iter().map(named).collect(), time)
    });
    Ok(ThreadUsed {
        turns,
        below,
        by_profile,
        time,
    })
}
