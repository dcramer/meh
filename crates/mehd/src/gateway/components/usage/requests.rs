use super::{Book, Knows, time};
use crate::{
    gateway::{
        Gateway, Result, View,
        shared::{access::Caller, api::Routes},
    },
    now_ms,
};
use meh_link::api::{
    activity::{Activity, GetActivity},
    usage::{Below, GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
};
use std::collections::BTreeSet;

pub fn routes() -> Routes {
    Routes::default()
        .on(get_activity)
        .on(get_usage)
        .on(get_thread_usage)
}

fn book(view: &View) -> Book {
    view.mine::<Book>().clone()
}

pub async fn get_activity(gateway: Gateway, _: Caller, asked: GetActivity) -> Result<Activity> {
    let (book, knows) = gateway.with(|core| {
        let view = core.view();
        let threads = view.index().threads.iter();
        let parents = threads.filter_map(|(id, its)| Some((*id, its.summary.parent?)));
        let parents = parents.collect();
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
    Ok(found)
}

pub async fn get_usage(gateway: Gateway, _: Caller, asked: GetUsage) -> Result<UsageKept> {
    let book = gateway.with(|core| book(&core.view()));
    let used = book.used(asked.since.starts())?;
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
    let book = gateway.with(|core| book(&core.view()));
    let (turns, below) = (book.turns(thread)?, book.below(thread)?);
    let by_profile = book.by_profile(thread)?;
    let past = book.turns_with_those_below(thread)?;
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
