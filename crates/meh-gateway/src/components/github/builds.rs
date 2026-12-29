#[cfg(test)]
mod tests;

use super::{
    LONGEST_LOOK, Look, State, graphql,
    pulls::{between, once_allowed},
    rules::is_among,
};
use crate::{
    Gateway, View,
    base::work::{Did, Every, Job, Next},
    now_ms,
    shared::github::Pace,
};
use meh_link::api::{
    Index,
    background_jobs::{JobKey, JobKind},
    gateway_rpc,
};
use meh_proto::{
    ci_watch::{BuildStatus, WatchTarget},
    event::Awaited,
    id::{DeviceId, WaitId},
    thread::Summary,
};
use std::collections::{BTreeMap, BTreeSet};

const MOST: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Builds {
    looked_for: BTreeSet<WaitId>,
    looked_ms: u64,
}

type Wanted = BTreeMap<WatchTarget, BTreeSet<DeviceId>>;

fn key() -> JobKey {
    JobKey::new(JobKind::PullRequests, "builds")
}

fn waited_for(summary: &Summary) -> impl Iterator<Item = (WaitId, &WatchTarget)> {
    summary.waits.iter().filter_map(|wait| match &wait.what {
        Awaited::Build { of } => Some((wait.id, of)),
        _ => None,
    })
}

fn sought(index: &Index) -> Vec<(WaitId, DeviceId, &WatchTarget)> {
    let open = index.threads.values();
    let open = open.filter(|listed| listed.summary.archived.is_none());
    let mut all: Vec<_> = open
        .flat_map(|listed| waited_for(&listed.summary).map(|(id, of)| (id, listed.worker, of)))
        .collect();
    all.sort();
    all
}

fn wanted(index: &Index, now_called: impl Fn(&str) -> String) -> Wanted {
    let mut its = BTreeMap::<DeviceId, Vec<String>>::new();
    let mut all = Wanted::new();
    for (_, worker, of) in sought(index) {
        let its = its
            .entry(worker)
            .or_insert_with(|| index.state.repositories_for(worker));
        let is_known = all.contains_key(of);
        if is_among(its, &[of.repository()], &now_called) && (is_known || all.len() < MOST) {
            all.entry(of.clone()).or_default().insert(worker);
        }
    }
    all
}

fn waits(index: &Index) -> BTreeSet<WaitId> {
    sought(index).into_iter().map(|(id, ..)| id).collect()
}

pub fn has_changed(before: Option<&Summary>, now: Option<&Summary>) -> bool {
    let of = |summary: Option<&Summary>| -> Vec<WaitId> {
        let waits = summary.into_iter().flat_map(waited_for);
        waits.map(|(id, _)| id).collect()
    };
    of(before) != of(now)
}

pub fn plan(view: &mut View) {
    if view.work(|work| work.joins(&key())).is_some() {
        return;
    }
    let now = now_ms();
    let looks_for = waits(view.index());
    let github = view.github();
    if looks_for.is_empty() || !github.is_signed_in() {
        view.mine_mut::<State>().builds = Builds::default();
        view.work(|work| work.stop(&key()));
        return;
    }
    let builds = &view.mine::<State>().builds;
    let is_new = !looks_for.is_subset(&builds.looked_for);
    let last_ms = Some(builds.looked_ms).filter(|at| *at <= now);
    let next = |pace| match last_ms {
        Some(_) if is_new && pace == Pace::Usual => Some(now),
        Some(at) => Some(at + between(pace).as_millis() as u64),
        None => Some(now),
    };
    let at = once_allowed(github, next).unwrap_or(now);
    view.work(|work| {
        let job = Job {
            key: key(),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST_LOOK,
            is_shown: false,
        };
        work.want(job, looks);
        work.at(&key(), at, now);
    });
}

async fn looks(gateway: Gateway, _: String) -> Did {
    let (github, look, all) = gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let github = view.github().clone();
        let looked_for = waits(view.index());
        let all = wanted(view.index(), |name| github.now_called(name));
        view.mine_mut::<State>().builds = Builds {
            looked_for,
            looked_ms: now,
        };
        (github, Look::begins(&mut view, now), all)
    });
    let found = graphql::built(&github, all.keys()).await;
    gateway.with(|core| {
        let mut view = core.view();
        if !look.counts(&view) {
            return;
        }
        let built = found.values().flatten();
        let is_told = |built: &&BuildStatus| {
            built.is_over(true) || matches!(built.of, WatchTarget::Run { .. })
        };
        for built in built.filter(is_told) {
            for worker in all.get(&built.of).into_iter().flatten() {
                let is = Box::new(built.clone());
                let at_ms = look.asked_ms;
                view.send(*worker, gateway_rpc::Checked { at_ms, is });
            }
        }
    });
    let trouble = found.into_values().find_map(Result::err);
    trouble.map_or(Ok(Next::Never), |trouble| Err(trouble.into()))
}
