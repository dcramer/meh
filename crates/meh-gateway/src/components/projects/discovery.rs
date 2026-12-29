use super::{State, names::known_as};
use crate::{Gateway, Result, View, now_ms, shared::access::Caller};
use meh_link::{
    api::{
        FoundRepository, GitHubRepository, gateway_rpc, projects::ProjectOffer, worker_commands,
    },
    rpc::read,
    shared::State as Settings,
    text_sanitize::on_one_line,
};
use meh_proto::id::DeviceId;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const MOST_ON_A_DEVICE: usize = 500;
const LONGEST_PATH: usize = 4096;
const LONGEST_REMOTE: usize = 512;
const LONGEST_NAME: usize = 200;
const KNOWN_FOR: Duration = Duration::from_secs(10 * 60);
const LOOKS_WITHIN: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listed {
    asked_ms: u64,
    repositories: Vec<FoundRepository>,
}

impl Listed {
    fn is_recent(&self, now_ms: u64) -> bool {
        let age = now_ms.checked_sub(self.asked_ms);
        age.is_some_and(|age| age < KNOWN_FOR.as_millis() as u64)
    }
}

fn fits(text: &str, longest: usize) -> bool {
    (1..=longest).contains(&text.len())
}

fn cleaned(is: FoundRepository) -> Option<FoundRepository> {
    let shown = Some(on_one_line(&is.shown)).filter(|shown| !shown.is_empty());
    let clean = FoundRepository {
        shown: shown.unwrap_or_else(|| on_one_line(&is.path)),
        name: on_one_line(&is.name),
        remote: is
            .remote
            .filter(|remote| fits(remote, LONGEST_REMOTE) && on_one_line(remote) == **remote),
        ..is
    };
    let is_one = fits(&clean.path, LONGEST_PATH)
        && fits(&clean.shown, LONGEST_PATH)
        && fits(&clean.name, LONGEST_NAME);
    is_one.then_some(clean)
}

pub fn found_on(view: &mut View, device: DeviceId) -> Vec<FoundRepository> {
    let now = now_ms();
    let found = &mut view.mine_mut::<State>().found;
    found.retain(|_, its| its.is_recent(now));
    let its = found.get(&device);
    its.map(|its| its.repositories.clone()).unwrap_or_default()
}

pub async fn looks_on(gateway: &Gateway, caller: &Caller, device: DeviceId) -> Result<()> {
    let command = worker_commands::KnownRepositories {}.into();
    let what = gateway_rpc::Worker { command }.into();
    let found = gateway.ask_device(caller, device, None, what, LOOKS_WITHIN);
    let found = read::<worker_commands::KnownRepositories>(found.await?)?;
    let found = found.into_iter().filter_map(cleaned);
    let listed = Listed {
        asked_ms: now_ms(),
        repositories: found.take(MOST_ON_A_DEVICE).collect(),
    };
    gateway.with(|core| {
        let mut view = core.view();
        if view.index().state.devices.contains_key(&device) {
            let found = &mut view.mine_mut::<State>().found;
            found.insert(device, listed);
        }
    });
    Ok(())
}

#[derive(Default)]
pub struct Left {
    pub offers: Vec<ProjectOffer>,
    pub some_are_projects: bool,
}

pub fn offers(
    settings: &Settings,
    on_device: &[FoundRepository],
    on_github: &[GitHubRepository],
    now_called: &dyn Fn(&str) -> String,
) -> Left {
    let names = |remote: &str| known_as(remote, now_called);
    let (mut remotes, mut without) = (BTreeSet::new(), BTreeMap::new());
    for (id, project) in settings.real_projects() {
        match &project.remote {
            Some(remote) => remotes.extend(names(remote)),
            None => drop(without.insert(*id, project.name.as_str())),
        }
    }
    let has_its_name = |name: &str| without.values().any(|its| *its == name);
    let is_used = |found: &FoundRepository| {
        let is_its = found.used_for.is_some_and(|id| without.contains_key(&id));
        is_its || (found.remote.is_none() && has_its_name(&found.name))
    };
    let folders = on_device.iter().map(|it| {
        let offer = ProjectOffer {
            name: it.name.clone(),
            remote: it.remote.clone(),
            path: Some(it.path.clone()),
            shown: Some(it.shown.clone()),
            last_used_ms: Some(it.touched_ms).filter(|at| *at > 0),
        };
        (offer, is_used(it))
    });
    let there = on_github.iter().map(|it| {
        let offer = ProjectOffer {
            name: it.name.clone(),
            remote: Some(it.remote.clone()),
            path: None,
            shown: None,
            last_used_ms: Some(it.pushed_ms).filter(|at| *at > 0),
        };
        (offer, false)
    });
    let mut all: Vec<_> = folders.chain(there).collect();
    all.sort_by_key(|(offer, _)| (offer.path.is_none(), Reverse(offer.last_used_ms)));
    let (mut left, mut listed) = (Left::default(), BTreeSet::new());
    for (offer, is_used) in all {
        let its = offer.remote.as_deref().map(names).unwrap_or_default();
        if is_used || its.iter().any(|name| remotes.contains(name)) {
            left.some_are_projects = true;
        } else if !its.iter().any(|name| listed.contains(name)) {
            listed.extend(its);
            left.offers.push(offer);
        }
    }
    left.offers.sort_by_key(|offer| Reverse(offer.last_used_ms));
    left
}
