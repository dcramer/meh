use crate::{
    Gateway, Result,
    shared::{
        access::{Asker, Caller},
        api::{Goes, Listener},
        legacy_chats,
    },
};
use meh_link::{
    api::{Listed, gateway_rpc, threads::SearchThreads},
    rpc::read,
    search::{Hit, Results},
    thread_search::with_those_above,
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::mpsc;
use tracing::Instrument;

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const WAITING: usize = 16;

pub fn searches(gateway: &Gateway, by: &Asker, search: &SearchThreads) -> mpsc::Receiver<Results> {
    let (out, answers) = mpsc::channel(WAITING);
    let mut search = search.clone();
    let (knows_spaces, knows_chats) = (search.knows_spaces, search.knows_chats);
    let devices: BTreeSet<_> = gateway.with(|core| {
        let view = core.view();
        legacy_chats::resolve_targets(&view, &mut search);
        let only = search.target();
        let threads = view.index().threads.values();
        let wanted = threads.filter(|its| only.is_none_or(|only| its.target == only));
        wanted.map(|listed| listed.worker).collect()
    });
    let only = search.target();
    let left = out.clone();
    for worker in devices {
        let (gateway, by, search) = (gateway.clone(), by.clone(), search.clone());
        let out = out.clone();
        let asking = async move {
            let results = match searches_on(&gateway, &by, worker, search).await {
                Ok(mut hits) => {
                    let threads = gateway.with(|core| {
                        let view = core.view();
                        let threads = &view.index().threads;
                        let is_its = |its: &Listed| its.worker == worker;
                        let is_shown = |its: &Listed| its.target.is_shown_if(knows_spaces);
                        let is_wanted = |its: &Listed| only.is_none_or(|only| its.target == only);
                        hits.retain(|hit| {
                            let its = threads.get(&hit.thread);
                            its.is_some_and(|its| is_its(its) && is_shown(its) && is_wanted(its))
                        });
                        let hits = hits.iter().map(|hit| hit.thread);
                        let mut shown = with_those_above(threads, hits);
                        shown.retain(|_, its| is_shown(its));
                        legacy_chats::reply_as_known(knows_chats, &mut shown);
                        shown
                    });
                    Results::Hits {
                        worker,
                        hits,
                        threads,
                    }
                }
                Err(why) => {
                    tracing::debug!("couldn't search a device: {why}");
                    Results::NoAnswer { worker }
                }
            };
            let _ = out.send(results).await;
        };
        let (gives_up, asking) = (left.clone(), asking.in_current_span());
        tokio::spawn(async move {
            tokio::select! {
                () = asking => {}
                () = gives_up.closed() => {}
            }
        });
    }
    answers
}

async fn searches_on(
    gateway: &Gateway,
    by: &Asker,
    device: DeviceId,
    search: SearchThreads,
) -> Result<Vec<Hit>> {
    let what = gateway_rpc::Search { search }.into();
    let told = gateway.ask_device(by, device, None, what, ANSWERS_WITHIN);
    Ok(read::<gateway_rpc::Search>(told.await?)?)
}

pub async fn search_threads(
    gateway: Gateway,
    caller: Caller,
    asked: SearchThreads,
    listener: Listener<Results>,
) -> Result<Goes> {
    let mut answers = searches(&gateway, &caller.into(), &asked);
    Ok(Box::pin(async move {
        while let Some(results) = answers.recv().await {
            if !listener.hears(&results).await {
                return;
            }
        }
        listener.hears(&Results::Done).await;
    }))
}
