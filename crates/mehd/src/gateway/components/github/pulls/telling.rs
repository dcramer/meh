use super::{
    super::{
        State,
        rules::{knows_its_pr, repositories_for},
    },
    held::{Held, LookedFor},
    pr_of,
};
use crate::gateway::{
    Gateway, View,
    base::work::{Did, Every, Job, Next},
};
use meh_link::api::{
    News, order,
    work::{Key, Kind},
};
use meh_proto::{id::DeviceId, pr::PrId};
use std::{collections::BTreeSet, time::Duration};

const LONGEST: Duration = Duration::from_secs(5 * 60);

fn key() -> Key {
    Key::new(Kind::PullRequests, "names")
}

pub fn shows(view: &mut View, pr: PrId, held: Option<&Held>) {
    let card = held.map(|held| {
        let mut card = held.known.is.card();
        card.trouble.clone_from(&held.known.trouble);
        Box::new(card)
    });
    view.show(News::Pr { pr, card });
}

pub fn tells(view: &mut View, id: &PrId) {
    let threads = view.index().threads.values();
    let its = threads.filter(|listed| pr_of(&listed.summary).as_ref() == Some(id));
    let workers: BTreeSet<_> = its.map(|listed| listed.worker).collect();
    for worker in workers {
        tell(view, worker, id);
    }
}

pub fn catch_up(view: &mut View, worker: DeviceId) {
    let threads = view.index().threads.values();
    let its = threads.filter(|listed| listed.worker == worker);
    let ids: BTreeSet<_> = its.filter_map(|listed| pr_of(&listed.summary)).collect();
    for id in &ids {
        tell(view, worker, id);
    }
}

fn may_be_told(view: &mut View, worker: DeviceId, id: &PrId) -> Option<bool> {
    let github = view.github();
    let now_called = |name: &str| github.now_called(name);
    let known = view.mine::<State>().pulls.known(id)?;
    let threads = &view.index().threads;
    let is_its_own = |thread| threads.get(thread).is_some_and(|its| its.worker == worker);
    let looked_for = view
        .mine::<State>()
        .pulls
        .looked_for(id)
        .into_iter()
        .flatten();
    let looked_for = looked_for.filter(|(thread, _)| is_its_own(thread));
    let looked_for = looked_for.map(|(thread, waits)| (*thread, waits.clone()));
    let looked_for: LookedFor = looked_for.collect();
    let settings = &view.index().state;
    let may = knows_its_pr(settings, worker, id, &known.is, now_called);
    let pr = may.then(|| Box::new(known.clone()));
    if let Some(pr) = pr {
        view.send(worker, order::Pr { pr, looked_for });
    }
    Some(may)
}

fn tell(view: &mut View, worker: DeviceId, id: &PrId) {
    if may_be_told(view, worker, id) == Some(false) {
        let to_tell = &mut view.mine_mut::<State>().pulls.to_tell;
        to_tell.insert((worker, id.clone()));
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
            .flat_map(|worker| repositories_for(settings, worker));
        let names: BTreeSet<_> = names.collect();
        (view.github().clone(), to_tell, names)
    });
    let names: Vec<_> = names.into_iter().collect();
    let has_learned = github.learn_names(&names).await.is_ok();
    gateway.with(|core| {
        let mut view = core.view();
        for (worker, id) in to_tell {
            let still = &mut view.mine_mut::<State>().pulls.to_tell;
            if still.remove(&(worker, id.clone())) && has_learned {
                may_be_told(&mut view, worker, &id);
            }
        }
    });
    Ok(Next::Never)
}
