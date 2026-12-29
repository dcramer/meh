use super::{State, fetching, is_as_it_says, model::Source};
use crate::{
    Gateway, GatewayError, Result, View,
    shared::access::{WorkerCaller, is_for},
};
use meh_daemon_common::packs::listed::Version;
use meh_link::{
    api::gateway_rpc::{self, GivenSkill},
    placement,
    shared::{SkillOrigin, State as Settings, ToolOwner, shares},
};
use meh_proto::{id::DeviceId, thread::ThreadTarget};
use std::collections::BTreeSet;

const SKILL_NOT_ASSIGNED: &str = "this device doesn't use that skill any more";
const SKILL_UNAVAILABLE: &str = "the gateway couldn't get that skill from where it's from";

pub(super) fn project_uses_source(
    settings: &Settings,
    target: impl Into<ThreadTarget>,
    from: &SkillOrigin,
) -> bool {
    let target = target.into();
    match from {
        SkillOrigin::Repository(repository) => {
            let repo_skills = settings.skills.get(repository);
            let group = settings.group_of(target);
            repo_skills
                .zip(group)
                .is_some_and(|(repo_skills, group)| shares(group, &repo_skills.group))
        }
        SkillOrigin::Connector(ToolOwner::Connector(id)) => {
            settings.connectors_for(target).contains(id)
        }
        SkillOrigin::Connector(ToolOwner::Extension(id)) => {
            settings.has_on(id.as_str()) && settings.uses(target, id.as_str())
        }
    }
}

fn sources_for_device<'a>(
    view: &'a View,
    worker: DeviceId,
) -> impl Iterator<Item = (&'a SkillOrigin, &'a Source)> {
    let index = view.index();
    let settings = &index.state;
    let projects = settings.projects.keys().copied().map(ThreadTarget::Project);
    let chats = settings.chats.keys().copied().map(ThreadTarget::Chat);
    let shared = projects.chain(chats).filter(|target| {
        is_for(settings, worker, *target) && placement::runs(index, worker, *target).is_ok()
    });
    let spaces = index.spaces.iter();
    let spaces = spaces.filter(|(_, its)| its.owner_device_id == worker && !its.unavailable);
    let spaces = spaces.filter(|(space, _)| placement::runs_space(index, worker, **space).is_ok());
    let spaces = spaces.map(|(space, _)| ThreadTarget::Space(*space));
    let targets: Vec<_> = shared.chain(spaces).collect();
    let sources = view.mine::<State>().sources.iter();
    let sources = sources.map(|(from, source)| (from, &**source));
    sources.filter(move |(from, source)| {
        let mut targets = targets.iter();
        targets.any(|target| project_uses_source(settings, *target, from))
            && is_as_it_says(view, from, source)
    })
}

pub(super) fn skills_for_device(view: &View, worker: DeviceId) -> Vec<GivenSkill> {
    let skills = sources_for_device(view, worker).flat_map(|(from, source)| {
        let entries = source.all_given();
        entries.map(|(id, version)| GivenSkill {
            from: from.clone(),
            id: id.to_owned(),
            name: version.name.clone(),
            about: version.about.clone(),
            sum: version.sum.clone(),
        })
    });
    skills.collect()
}

pub(super) fn sync_all_devices(view: &mut View) {
    for worker in view.linked() {
        sync_device(view, worker);
    }
}

pub(super) fn sync_device(view: &mut View, worker: DeviceId) {
    let skills = skills_for_device(view, worker);
    let last_sent_skills = &mut view.mine_mut::<State>().last_sent_skills;
    if last_sent_skills.get(&worker) != Some(&skills) {
        last_sent_skills.insert(worker, skills.clone());
        view.send(worker, gateway_rpc::Skills { skills });
    }
}

fn find_assigned_version(
    view: &View,
    worker: DeviceId,
    sum: &str,
    tried: &BTreeSet<SkillOrigin>,
) -> Option<(SkillOrigin, Version)> {
    view.still_works().ok()?;
    let untried = sources_for_device(view, worker).filter(|(from, _)| !tried.contains(from));
    let mut all = untried.flat_map(|(from, source)| {
        let entries = source.all_given();
        entries.map(move |(_, version)| (from, version))
    });
    let (from, version) = all.find(|(_, version)| version.sum == sum)?;
    Some((from.clone(), version.clone()))
}

async fn load_or_fetch_archive(
    gateway: &Gateway,
    from: &SkillOrigin,
    version: &Version,
) -> Result<Vec<u8>> {
    if let Some(archive) = fetching::read_approved(gateway, from, version).await {
        return Ok(archive);
    }
    let fetch = gateway.with(|core| fetching::now(&mut core.view(), from));
    fetch.ends().await?;
    let archive = fetching::read_approved(gateway, from, version).await;
    archive.ok_or_else(|| GatewayError::Worker(SKILL_UNAVAILABLE.into()))
}

pub async fn skill_archive_for_device(
    gateway: Gateway,
    caller: WorkerCaller,
    sum: String,
) -> Result<Vec<u8>> {
    let find_next = |tried: &BTreeSet<_>| {
        gateway.with(|core| find_assigned_version(&core.view(), caller.device(), &sum, tried))
    };
    let mut tried = BTreeSet::new();
    let mut last_error = GatewayError::Worker(SKILL_NOT_ASSIGNED.into());
    while let Some((from, version)) = find_next(&tried) {
        match load_or_fetch_archive(&gateway, &from, &version).await {
            Ok(archive) if find_next(&tried).is_some() => return Ok(archive),
            Ok(_) => return Err(GatewayError::Worker(SKILL_NOT_ASSIGNED.into())),
            Err(error) => last_error = error,
        }
        tried.insert(from);
    }
    Err(last_error)
}
