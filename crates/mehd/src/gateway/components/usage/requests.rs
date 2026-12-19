use super::Book;
use crate::gateway::{
    Gateway, Result, View,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::usage::{Below, GetThreadUsage, GetUsage, ThreadUsed, UsageKept};

pub fn routes() -> Routes {
    Routes::default().on(get_usage).on(get_thread_usage)
}

fn book(view: &View) -> Book {
    view.mine::<Book>().clone()
}

pub async fn get_usage(gateway: Gateway, _: Caller, asked: GetUsage) -> Result<UsageKept> {
    let book = gateway.with(|core| book(&core.view()));
    Ok(UsageKept {
        used: book.used(asked.since.starts())?,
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
    let below = gateway.with(|core| {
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
        below.into_iter().map(named).collect()
    });
    Ok(ThreadUsed {
        turns,
        below,
        by_profile,
    })
}
