use super::{
    super::{State, rules::knows_its_pr},
    cache::Held,
    prs_of,
};
use crate::{
    Gateway, View,
    base::work::{Did, Every, Job, Next},
};
use meh_link::api::{
    HeardPr, News,
    background_jobs::{JobKey, JobKind},
    gateway_rpc,
};
use meh_proto::{id::DeviceId, pr::PrId};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const LONGEST: Duration = Duration::from_secs(5 * 60);

fn key() -> JobKey {
    JobKey::new(JobKind::PullRequests, "names")
}

pub fn shows(view: &mut View, pr: PrId, held: Option<&Held>) {
    let card = held.map(|held| {
        let mut card = held.known.is.card();
        card.trouble.clone_from(&held.known.trouble);
        Box::new(card)
    });
    view.show(News::Pr { pr, card });
}

pub fn tells(view: &mut View, ids: &BTreeSet<PrId>) {
    let mut of_each = BTreeMap::<DeviceId, BTreeSet<PrId>>::new();
    for listed in view.index().threads.values() {
        let its = prs_of(&listed.summary).map(|(id, _)| id);
        let its: Vec<_> = its.filter(|id| ids.contains(id)).collect();
        if !its.is_empty() {
            of_each.entry(listed.worker).or_default().extend(its);
        }
    }
    for (worker, ids) in of_each {
        tell(view, worker, &ids);
    }
}

pub fn catch_up(view: &mut View, worker: DeviceId) {
    let threads = view.index().threads.values();
    let its = threads.filter(|listed| listed.worker == worker);
    let ids = its.flat_map(|listed| prs_of(&listed.summary).map(|(id, _)| id));
    let ids = ids.collect();
    tell(view, worker, &ids);
}

enum May {
    Hear(HeardPr),
    NotSay,
}

fn may_hear(view: &View, worker: DeviceId, id: &PrId) -> Option<May> {
    let github = view.github();
    let now_called = |name: &str| github.now_called(name);
    let known = view.mine::<State>().pulls.known(id)?;
    let threads = &view.index().threads;
    let is_its_own = |thread| threads.get(thread).is_some_and(|its| its.worker == worker);
    let looked_for = view.mine::<State>().pulls.looked_for(id);
    let looked_for = looked_for.into_iter().flatten();
    let looked_for = looked_for.filter(|(thread, _)| is_its_own(thread));
    let looked_for = looked_for.map(|(thread, waits)| (*thread, waits.clone()));
    let settings = &view.index().state;
    Some(
        match knows_its_pr(settings, worker, id, &known.is, now_called) {
            true => May::Hear(HeardPr {
                pr: Box::new(known.clone()),
                looked_for: looked_for.collect(),
            }),
            false => May::NotSay,
        },
    )
}

fn says(view: &mut View, worker: DeviceId, ids: &BTreeSet<PrId>) -> Vec<PrId> {
    let (mut each, mut unsaid) = (vec![], vec![]);
    for id in ids {
        match may_hear(view, worker, id) {
            Some(May::Hear(pr)) => each.push(pr),
            Some(May::NotSay) => unsaid.push(id.clone()),
            None => {}
        }
    }
    let info = view.index().workers.get(&worker);
    let hears_all = info.is_some_and(|info| info.threads.follows_several_prs);
    if hears_all && !each.is_empty() {
        view.send(worker, gateway_rpc::Prs { each });
    } else {
        for HeardPr { pr, looked_for } in each {
            view.send(worker, gateway_rpc::Pr { pr, looked_for });
        }
    }
    unsaid
}

fn tell(view: &mut View, worker: DeviceId, ids: &BTreeSet<PrId>) {
    let unsaid = says(view, worker, ids);
    if !unsaid.is_empty() {
        let to_tell = &mut view.mine_mut::<State>().pulls.to_tell;
        to_tell.extend(unsaid.into_iter().map(|id| (worker, id)));
        let job = Job {
            key: key(),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST,
            is_shown: false,
        };
        view.work(|work| {
            work.want(job, learns_names);
            work.again(&key());
        });
    }
}

async fn learns_names(gateway: Gateway, _: String) -> Did {
    let (github, to_tell, names) = gateway.with(|core| {
        let view = core.view();
        let to_tell = view.mine::<State>().pulls.to_tell.clone();
        let workers: BTreeSet<_> = to_tell.iter().map(|(worker, _)| *worker).collect();
        let settings = &view.index().state;
        let names = workers
            .into_iter()
            .flat_map(|worker| settings.repositories_for(worker));
        let names: BTreeSet<_> = names.collect();
        (view.github().clone(), to_tell, names)
    });
    let names: Vec<_> = names.into_iter().collect();
    let has_learned = github.learn_names(&names).await.is_ok();
    gateway.with(|core| {
        let mut view = core.view();
        let mut of_each = BTreeMap::<DeviceId, BTreeSet<PrId>>::new();
        for (worker, id) in to_tell {
            let still = &mut view.mine_mut::<State>().pulls.to_tell;
            if still.remove(&(worker, id.clone())) && has_learned {
                of_each.entry(worker).or_default().insert(id);
            }
        }
        for (worker, ids) in of_each {
            says(&mut view, worker, &ids);
        }
    });
    Ok(Next::Never)
}
