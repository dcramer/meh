use super::{Change, Said, SaidBy, State, cleaned, make};
use crate::{
    Gateway, GatewayError, Keep, Step, View, While,
    base::work::{Did, Every, Job, Next},
    shared::access::Caller,
};
use meh_link::{
    api::{
        Index, WorkerInfo,
        agents::ModelsSaid,
        background_jobs::{JobKey, JobKind},
        gateway_rpc, worker_commands,
    },
    placement,
    rpc::{RpcError, read},
    shared::State as Settings,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness, Model},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const EVERY: Every = Every {
    open: Some(Duration::from_secs(30 * 60)),
    closed: Some(Duration::from_secs(6 * 60 * 60)),
};
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const MOST_ASKED: usize = 3;
const NOBODY_COULD: &str = "no device could list its models";
const LONGEST_LOOK: Duration = Duration::from_secs(4 * 60);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum With {
    Version(String),
    Unknown(DeviceId),
}

type Lookup = (ProfileId, With);

fn are_alike(account: &Account) -> bool {
    account.is_shared() && account.provider().is_none()
}

fn key((profile, with): &Lookup) -> JobKey {
    let with = match with {
        With::Version(version) => version.clone(),
        With::Unknown(device) => device.to_string(),
    };
    JobKey::new(JobKind::Models, format!("{profile}/{with}"))
}

pub(super) fn version(info: &WorkerInfo, harness: Harness) -> Option<&str> {
    let its = info.agents.versions.get(harness.reported_as())?;
    Some(its.version.as_str()).filter(|version| !version.is_empty())
}

fn newest<'a>(by: &'a SaidBy, version: &str) -> Option<&'a Said> {
    let same = by.values().filter(|said| said.is.agent == version);
    same.max_by_key(|said| said.as_of_ms)
}

pub(super) fn on_each_device(
    index: &Index,
    settings: &Settings,
    profile: ProfileId,
    by: &SaidBy,
) -> SaidBy {
    let its = settings.profiles.get(&profile);
    let Some(shared) = its.filter(|its| are_alike(&its.account)) else {
        return by.clone();
    };
    let devices = by.keys().chain(index.workers.keys());
    let devices: BTreeSet<_> = devices
        .copied()
        .filter(|device| placement::could_use(settings, *device, profile))
        .collect();
    let on = |device: DeviceId| {
        let info = index.workers.get(&device);
        let version = info.and_then(|info| version(info, shared.harness));
        version
            .and_then(|version| newest(by, version))
            .or_else(|| by.get(&device))
            .cloned()
    };
    let all = devices.into_iter();
    all.filter_map(|device| Some((device, on(device)?)))
        .collect()
}

pub(super) fn for_all_alike(
    step: &Step,
    device: DeviceId,
    profile: ProfileId,
    said: &Said,
) -> Vec<Change> {
    let settings = step.settings();
    let its = settings.profiles.get(&profile);
    let shared = its.filter(|its| are_alike(&its.account));
    let is_alike =
        |info| shared.is_some_and(|its| version(info, its.harness) == Some(said.is.agent.as_str()));
    let workers = step.index().workers.iter();
    let alike = workers.filter(|(_, info)| is_alike(info));
    let devices: BTreeSet<_> = alike.map(|(id, _)| *id).chain([device]).collect();
    let devices = devices.into_iter();
    devices
        .filter(|device| placement::could_use(settings, *device, profile))
        .map(|device| Change {
            device,
            profile,
            said: Some(said.clone()),
        })
        .collect()
}

fn who_could_look(view: &View) -> BTreeMap<Lookup, BTreeSet<DeviceId>> {
    let index = view.index();
    let mut all = BTreeMap::<_, BTreeSet<_>>::new();
    let profiles = index.state.profiles.iter();
    for (profile, its) in profiles.filter(|(_, its)| are_alike(&its.account)) {
        for (device, info) in &index.workers {
            let agents = &info.agents;
            let can_look = info.online
                && agents.profiles.contains(profile)
                && agents
                    .installed
                    .iter()
                    .any(|of| of == its.harness.reported_as());
            if can_look {
                let version = version(info, its.harness).map(str::to_owned);
                let with = version.map_or(With::Unknown(*device), With::Version);
                all.entry((*profile, with)).or_default().insert(*device);
            }
        }
    }
    all
}

fn last_ms(by: Option<&SaidBy>, with: &With) -> Option<u64> {
    let said = match with {
        With::Version(version) => newest(by?, version),
        With::Unknown(device) => by?.get(device).filter(|said| said.is.agent.is_empty()),
    };
    said.map(|said| said.as_of_ms)
}

pub(super) fn follow(view: &mut View) {
    let lookups = who_could_look(view);
    let keys = lookups.keys().map(key).collect();
    let could = |its: &(ProfileId, DeviceId)| {
        let mut all = lookups.iter();
        all.any(|((profile, _), devices)| *profile == its.0 && devices.contains(&its.1))
    };
    view.mine_mut::<State>().couldnt_say.retain(could);
    let said = &view.mine::<State>().said;
    let jobs: Vec<_> = lookups
        .into_keys()
        .map(|lookup| {
            let job = Job {
                key: key(&lookup),
                every: EVERY,
                last_ms: last_ms(said.get(&lookup.0), &lookup.1),
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            (job, lookup)
        })
        .collect();
    view.work(|work| {
        work.keep_only(JobKind::Models, &keys);
        for (job, lookup) in jobs {
            work.want(job, move |gateway, _| look(gateway, lookup.clone()));
        }
    });
}

fn who_to_ask(view: &View, lookup: &Lookup) -> Vec<DeviceId> {
    let devices = who_could_look(view).remove(lookup).unwrap_or_default();
    let couldnt_say = &view.mine::<State>().couldnt_say;
    let mut devices: Vec<_> = devices.into_iter().collect();
    devices.sort_by_key(|device| couldnt_say.contains(&(lookup.0, *device)));
    devices.truncate(MOST_ASKED);
    devices
}

fn couldnt_say(view: &mut View, lookup: &Lookup, device: DeviceId) {
    let profile = lookup.0;
    let all = who_could_look(view).remove(lookup).unwrap_or_default();
    let couldnt_say = &mut view.mine_mut::<State>().couldnt_say;
    couldnt_say.insert((profile, device));
    if all.iter().all(|its| couldnt_say.contains(&(profile, *its))) {
        couldnt_say.retain(|(of, _)| *of != profile);
    }
}

async fn asks(
    gateway: &Gateway,
    device: DeviceId,
    profile: ProfileId,
) -> Result<Vec<Model>, GatewayError> {
    let command = worker_commands::Models { profile }.into();
    let what = gateway_rpc::Worker { command }.into();
    let answer = gateway.ask_device(None::<&Caller>, device, None, what, ANSWERS_WITHIN);
    Ok(read::<worker_commands::Models>(answer.await?)?)
}

async fn look(gateway: Gateway, lookup: Lookup) -> Did {
    let devices = gateway.with(|core| who_to_ask(&core.view(), &lookup));
    let (profile, with) = lookup.clone();
    let mut failed = GatewayError::from(RpcError::from(NOBODY_COULD));
    for device in devices {
        match asks(&gateway, device, profile).await {
            Ok(models) => {
                let agent = match &with {
                    With::Version(version) => version.clone(),
                    With::Unknown(_) => String::new(),
                };
                if let Some(is) = cleaned(ModelsSaid { agent, models }) {
                    has_looked(&gateway, device, profile, is)?;
                    return Ok(Next::Usual);
                }
            }
            Err(error) => failed = error,
        }
        gateway.with(|core| couldnt_say(&mut core.view(), &lookup, device));
    }
    Err(failed.into())
}

fn has_looked(
    gateway: &Gateway,
    device: DeviceId,
    profile: ProfileId,
    is: ModelsSaid,
) -> Result<(), GatewayError> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let as_of_ms = step.now_ms();
            let all = for_all_alike(step, device, profile, &Said { is, as_of_ms });
            make(step, all)
        })
    })
}
