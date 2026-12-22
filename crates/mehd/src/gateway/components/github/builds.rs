#[cfg(test)]
mod tests;

use super::{
    LONGEST_LOOK, Look, State, asking,
    rules::{is_among, repositories_for},
};
use crate::{
    gateway::{
        Gateway, View,
        base::work::{Did, Every, Job, Next},
        shared::github::Pace,
    },
    now_ms,
};
use meh_link::api::{
    Index, order,
    work::{Key, Kind},
};
use meh_proto::{
    event::Awaited,
    id::{DeviceId, WaitId},
    thread::Summary,
    watched::Watched,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const USUAL: Duration = Duration::from_secs(30);
const SLOW: Duration = Duration::from_secs(5 * 60);
const MOST: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Builds {
    looked_for: BTreeSet<WaitId>,
    looked_ms: u64,
}

type Wanted = BTreeMap<Watched, BTreeSet<DeviceId>>;

fn key() -> Key {
    Key::new(Kind::PullRequests, "builds")
}

fn waited_for(summary: &Summary) -> impl Iterator<Item = (WaitId, &Watched)> {
    summary.waits.iter().filter_map(|wait| match &wait.what {
        Awaited::Build { of } => Some((wait.id, of)),
        _ => None,
    })
}

fn sought(index: &Index) -> Vec<(WaitId, DeviceId, &Watched)> {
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
            .or_insert_with(|| repositories_for(&index.state, worker));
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

fn between(pace: Pace) -> Duration {
    match pace {
        Pace::Usual => USUAL,
        Pace::Slow | Pace::Stopped => SLOW,
    }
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
    let pace = github.pace();
    let builds = &view.mine::<State>().builds;
    let is_new = !looks_for.is_subset(&builds.looked_for);
    let last_ms = Some(builds.looked_ms).filter(|at| *at <= now);
    let next_ms = last_ms.map_or(0, |at| at + between(pace).as_millis() as u64);
    let at = if is_new && pace == Pace::Usual {
        now
    } else {
        next_ms
    };
    view.work(|work| {
        let job = Job {
            key: key(),
            every: Every {
                open: Some(USUAL),
                closed: Some(USUAL),
            },
            last_ms: None,
            limit: LONGEST_LOOK,
            is_shown: false,
        };
        work.want(job, looks);
        work.at(&key(), at, now);
    });
}

async fn looks(gateway: Gateway, _: String) -> Did {
    let begun = gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let github = view.github().clone();
        let looked_ms = view.mine::<State>().builds.looked_ms;
        let is_early = looked_ms <= now && now - looked_ms < SLOW.as_millis() as u64;
        if github.pace() == Pace::Stopped || (github.pace() == Pace::Slow && is_early) {
            return None;
        }
        let looked_for = waits(view.index());
        let all = wanted(view.index(), |name| github.now_called(name));
        view.mine_mut::<State>().builds = Builds {
            looked_for,
            looked_ms: now,
        };
        let look = Look::begins(&mut view, now);
        Some((github, look, all))
    });
    let Some((github, look, all)) = begun else {
        return Ok(Next::Usual);
    };
    let found = asking::built(&github, all.keys()).await?;
    gateway.with(|core| {
        let mut view = core.view();
        if !look.counts(&view) {
            return;
        }
        for built in found.into_iter().filter(|built| built.is_over(true)) {
            for worker in all.get(&built.of).into_iter().flatten() {
                let is = Box::new(built.clone());
                let at_ms = look.asked_ms;
                view.send(*worker, order::Checked { at_ms, is });
            }
        }
    });
    Ok(Next::Usual)
}
