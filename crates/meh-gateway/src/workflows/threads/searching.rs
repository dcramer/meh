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
    placement,
    rpc::read,
    search::{Hit, Results},
    thread_search::with_those_above,
};
use meh_proto::{id::DeviceId, thread::ThreadTarget};
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::mpsc;
use tracing::Instrument;

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const WAITING: usize = 16;

pub fn searches(gateway: &Gateway, by: &Asker, search: &SearchThreads) -> mpsc::Receiver<Results> {
    searches_in_group(gateway, by, search, None)
}

pub fn searches_in_group(
    gateway: &Gateway,
    by: &Asker,
    search: &SearchThreads,
    in_group_of: Option<ThreadTarget>,
) -> mpsc::Receiver<Results> {
    let (out, answers) = mpsc::channel(WAITING);
    let mut search = search.clone();
    let (knows_spaces, knows_chats) = (search.knows_spaces, search.knows_chats);
    let (in_group_of, workers) = gateway.with(|core| {
        let view = core.view();
        legacy_chats::resolve_targets(&view, &mut search);
        let state = &view.index().state;
        let in_group_of = in_group_of.map(|target| state.resolve_target(target));
        let shows_spaces = knows_spaces && (in_group_of.is_none() || state.advanced.spaces);
        let mut wanted_by_worker: std::collections::BTreeMap<DeviceId, BTreeSet<ThreadTarget>> =
            std::collections::BTreeMap::new();
        let mut other_on_worker: BTreeSet<DeviceId> = BTreeSet::new();
        for its in view.index().threads.values() {
            if its.is_hidden_automation() {
                continue;
            }
            let matches = its.target.is_shown_if(shows_spaces)
                && search.matches_target(its.target)
                && in_group_of
                    .is_none_or(|group_of| placement::shares_a_group(state, group_of, its.target));
            if matches {
                wanted_by_worker
                    .entry(its.worker)
                    .or_default()
                    .insert(its.target);
            } else {
                other_on_worker.insert(its.worker);
            }
        }
        let workers: Vec<_> = wanted_by_worker
            .into_iter()
            .map(|(worker, targets)| {
                let narrow = in_group_of.is_some()
                    && search.target().is_none()
                    && other_on_worker.contains(&worker);
                let targets: Option<Vec<ThreadTarget>> =
                    narrow.then(|| targets.into_iter().collect());
                (worker, targets)
            })
            .collect();
        (in_group_of, workers)
    });
    let left = out.clone();
    for (worker, targets) in workers {
        let (gateway, by, search) = (gateway.clone(), by.clone(), search.clone());
        let out = out.clone();
        let asking = async move {
            let results = match searches_on(&gateway, &by, worker, search.clone(), targets).await {
                Ok(mut hits) => {
                    let threads = gateway.with(|core| {
                        let view = core.view();
                        let state = &view.index().state;
                        let threads = &view.index().threads;
                        let shows_spaces =
                            knows_spaces && (in_group_of.is_none() || state.advanced.spaces);
                        let is_its = |its: &Listed| its.worker == worker;
                        let is_shown = |its: &Listed| {
                            its.target.is_shown_if(shows_spaces) && !its.is_hidden_automation()
                        };
                        let is_wanted = |its: &Listed| {
                            search.matches_target(its.target)
                                && in_group_of.is_none_or(|group_of| {
                                    placement::shares_a_group(state, group_of, its.target)
                                })
                        };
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
    targets: Option<Vec<ThreadTarget>>,
) -> Result<Vec<Hit>> {
    let what = gateway_rpc::Search { search, targets }.into();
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
