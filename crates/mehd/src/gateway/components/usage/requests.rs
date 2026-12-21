use super::{Book, time};
use crate::{
    gateway::{
        Gateway, Result, View,
        shared::{access::Caller, api::Routes},
    },
    now_ms,
};
use meh_link::api::usage::{Below, GetThreadUsage, GetUsage, ThreadUsed, UsageKept};
use std::collections::BTreeSet;

pub fn routes() -> Routes {
    Routes::default().on(get_usage).on(get_thread_usage)
}

fn book(view: &View) -> Book {
    view.mine::<Book>().clone()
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
