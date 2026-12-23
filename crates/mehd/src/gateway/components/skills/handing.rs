use super::{State, fetching, is_as_it_says, model::Source};
use crate::{
    gateway::{
        Gateway, GatewayError, Result, View,
        shared::access::{Caller, is_for},
    },
    packs::listed::Version,
};
use meh_link::{
    api::order::{self, GivenSkill},
    place,
    shared::{SkillsFrom, State as Settings, Whose, shares},
};
use meh_proto::id::{DeviceId, ProjectId};
use std::collections::BTreeSet;

const GONE: &str = "this device doesn't use that skill any more";
const NOT_YET: &str = "the gateway couldn't get that skill from where it's from";

fn uses(settings: &Settings, project: ProjectId, from: &SkillsFrom) -> bool {
    match from {
        SkillsFrom::Repository(repository) => {
            let its = settings.skills.get(repository);
            let project = settings.projects.get(&project);
            its.zip(project)
                .is_some_and(|(its, project)| shares(&project.group, &its.group))
        }
        SkillsFrom::Connector(Whose::Connector(id)) => {
            let its = settings.projects.get(&project);
            its.is_some_and(|its| its.connectors.contains(id))
        }
        SkillsFrom::Connector(Whose::Extension(id)) => {
            settings.has_on(id.as_str()) && settings.has_tools_of(project, id.as_str())
        }
    }
}

fn for_device<'a>(
    view: &'a View,
    worker: DeviceId,
) -> impl Iterator<Item = (&'a SkillsFrom, &'a Source)> {
    let index = view.index();
    let settings = &index.state;
    let projects = settings.projects.keys().copied();
    let projects = projects.filter(|project| {
        is_for(settings, worker, *project) && place::runs(index, worker, *project).is_ok()
    });
    let projects: Vec<_> = projects.collect();
    let sources = view.mine::<State>().sources.iter();
    let sources = sources.map(|(from, source)| (from, &**source));
    sources.filter(move |(from, source)| {
        let mut projects = projects.iter();
        projects.any(|project| uses(settings, *project, from)) && is_as_it_says(view, from, source)
    })
}

pub(super) fn given_to(view: &View, worker: DeviceId) -> Vec<GivenSkill> {
    let skills = for_device(view, worker).flat_map(|(from, source)| {
        let its = source.all_given();
        its.map(|(id, version)| GivenSkill {
            from: from.clone(),
            id: id.to_owned(),
            name: version.name.clone(),
            about: version.about.clone(),
            sum: version.sum.clone(),
        })
    });
    skills.collect()
}

pub(super) fn tell_everyone(view: &mut View) {
    for worker in view.linked() {
        tell(view, worker);
    }
}

pub(super) fn tell(view: &mut View, worker: DeviceId) {
    let skills = given_to(view, worker);
    let told = &mut view.mine_mut::<State>().told;
    if told.get(&worker) != Some(&skills) {
        told.insert(worker, skills.clone());
        view.send(worker, order::Skills { skills });
    }
}

fn its(
    view: &View,
    worker: DeviceId,
    sum: &str,
    tried: &BTreeSet<SkillsFrom>,
) -> Option<(SkillsFrom, Version)> {
    view.still_works().ok()?;
    let untried = for_device(view, worker).filter(|(from, _)| !tried.contains(from));
    let mut all = untried.flat_map(|(from, source)| {
        let its = source.all_given();
        its.map(move |(_, version)| (from, version))
    });
    let (from, version) = all.find(|(_, version)| version.sum == sum)?;
    Some((from.clone(), version.clone()))
}

async fn read(gateway: &Gateway, from: &SkillsFrom, version: &Version) -> Result<Vec<u8>> {
    if let Some(written) = fetching::read_approved(gateway, from, version).await {
        return Ok(written);
    }
    let coming = gateway.with(|core| fetching::now(&mut core.view(), from));
    coming.ends().await?;
    let written = fetching::read_approved(gateway, from, version).await;
    written.ok_or_else(|| GatewayError::Worker(NOT_YET.into()))
}

pub async fn skill_for(gateway: Gateway, caller: Caller, sum: String) -> Result<Vec<u8>> {
    let finds =
        |tried: &BTreeSet<_>| gateway.with(|core| its(&core.view(), caller.device(), &sum, tried));
    let mut tried = BTreeSet::new();
    let mut why = GatewayError::Worker(GONE.into());
    while let Some((from, version)) = finds(&tried) {
        match read(&gateway, &from, &version).await {
            Ok(written) if finds(&tried).is_some() => return Ok(written),
            Ok(_) => return Err(GatewayError::Worker(GONE.into())),
            Err(error) => why = error,
        }
        tried.insert(from);
    }
    Err(why)
}
