mod adding;
mod cache;
mod device_skills;
mod distribution;
mod fetching;
mod finding;
mod from_github;
mod legacy_migration;
mod model;
mod polling;
mod provider;
mod reading;
mod reported;
mod repository_files;
mod requests;
mod store;
#[cfg(test)]
pub mod tests;
mod view_model;

use self::{
    cache::{Copies, Place},
    model::Source,
};
use crate::{
    GatewayError, Result, Step, View,
    base::{GatewayStorage, Tx},
    shared::sign_ins,
};
use meh_link::{
    api::{News, gateway_rpc::GivenSkill, github::GitHub, skill_sources::SkillSource},
    shared::{self, SkillOrigin, ToolOwner},
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub use adding::{AddSkills, group_of};
pub use distribution::skill_archive_for_device;
pub use finding::{SkillsFound, SkillsToTurnOn, SkillsWanted, VisitedSkills, listed_for_agents};
pub use legacy_migration::INTO_ONE_SYSTEM;
#[cfg(test)]
pub use polling::look;
pub use polling::{SkillsRead, follows_a_connector};
pub use provider::{Fetching, Provider, Says, Unhad};
pub use reading::{review_requested, review_requested_file};
pub use requests::{check, look_now, routes};
pub use store::{NOTHING_FROM_CONNECTORS, NOTHING_PERSONAL, WITHOUT_MARKS};

type Sources = BTreeMap<SkillOrigin, Arc<Source>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    sources: Sources,
    copies: Copies,
    provider: Provider,
    said: BTreeMap<SkillOrigin, Says>,
    lacked: BTreeMap<SkillOrigin, Vec<fetching::Lacks>>,
    held_up: fetching::HeldUp,
    last_sent_skills: BTreeMap<DeviceId, Vec<GivenSkill>>,
    device_skills: device_skills::DeviceSkillCache,
    requested: Vec<AddSkills>,
    brought: reported::Brought,
}

pub fn load(tx: &Tx, storage: &GatewayStorage, provider: Provider) -> Result<State> {
    legacy_migration::take_over(tx, storage)?;
    Ok(State {
        sources: store::sources(tx)?,
        requested: adding::requested(tx)?,
        copies: Copies::load(&storage.skills_root())?,
        brought: reported::Brought::load(tx)?,
        provider,
        ..State::default()
    })
}

fn refused(why: impl Into<String>) -> GatewayError {
    GatewayError::Worker(why.into().into())
}

fn whose(from: &SkillOrigin) -> Option<ToolOwner> {
    match from {
        SkillOrigin::Connector(whose) => Some(*whose),
        SkillOrigin::Repository(_) => None,
    }
}

fn is_there(step: &Step, from: &SkillOrigin) -> bool {
    step.settings().has_source(from)
        || match from {
            SkillOrigin::Repository(repository) => step.unread_skills().contains(repository),
            SkillOrigin::Connector(whose) => step.unread().contains(whose),
        }
}

fn follows_github(all: &mut Sources, github: &GitHub) {
    for source in all.values_mut() {
        let Some(mark) = source.at.as_ref().and_then(|at| at.mark(github)) else {
            continue;
        };
        if source.mark != mark {
            Arc::make_mut(source).is_now_from(mark);
        }
    }
}

fn settle(step: &mut Step, change: impl FnOnce(&mut Sources)) -> Result<()> {
    let staged = step.staged::<Sources>().cloned();
    let before = staged.unwrap_or_else(|| step.mine::<State>().sources.clone());
    let mut all = before.clone();
    change(&mut all);
    all.retain(|from, _| is_there(step, from));
    for repository in step.settings().skills.keys() {
        let from = SkillOrigin::Repository(repository.clone());
        all.entry(from).or_default();
    }
    follows_github(&mut all, &step.index().github);
    all.retain(|from, source| whose(from).is_none() || !source.is_empty());
    let (none, now_ms) = (Arc::default(), step.now_ms());
    for (from, source) in &mut all {
        let before = before.get(from).unwrap_or(&none);
        if source != before {
            Arc::make_mut(source).notes_what_waits(before, now_ms);
        }
    }
    if all != before {
        store::put(step.tx(), &before, &all)?;
        let now = all.clone();
        step.change(move |state: &mut State| state.sources = now);
        step.stage(all.clone());
    }
    let shown = shown(
        step.settings(),
        &step.index().github,
        &all,
        step.mine::<State>(),
    );
    if step.index().skill_sources != shown {
        step.show(News::SkillSources { sources: shown });
    }
    Ok(())
}

fn change_one(all: &mut Sources, from: &SkillOrigin, change: impl FnOnce(&mut Source)) {
    change(Arc::make_mut(all.entry(from.clone()).or_default()));
}

fn shown(
    settings: &shared::State,
    github: &GitHub,
    all: &Sources,
    State {
        held_up, requested, ..
    }: &State,
) -> Vec<SkillSource> {
    let mut wanted: BTreeMap<_, view_model::WantedSince> = BTreeMap::new();
    let is_asked = |from: &SkillOrigin, id: &str| {
        let mut requested = requested.iter().filter(|its| its.from() == from);
        let source = all.get(from);
        source
            .is_some_and(|source| requested.any(|its| its.asks_about(github, source).contains(id)))
    };
    let all_wanted = settings.wanted_skills();
    for (from, id, asked) in all_wanted.filter(|(from, id, _)| !is_asked(from, id)) {
        let its = wanted.entry(from).or_default();
        its.insert(id.to_owned(), asked.at_ms);
    }
    let none = view_model::WantedSince::new();
    let each = all.iter().filter_map(|(from, source)| {
        let name = name(settings, from, source)?;
        let wanted = wanted.get(from).unwrap_or(&none);
        Some(SkillSource {
            lacks_its_account: source.lacks_its_account(github),
            ..source.shown(from.clone(), name, wanted, held_up.get(from))
        })
    });
    view_model::in_order(each.collect())
}

fn name(settings: &shared::State, from: &SkillOrigin, source: &Source) -> Option<String> {
    match from {
        SkillOrigin::Connector(whose) => sign_ins::name(settings, *whose).ok(),
        SkillOrigin::Repository(repository) => {
            settings.skills.get(repository)?;
            let known = source.at.as_ref().map(|at| at.name.clone());
            Some(known.unwrap_or_else(|| repository.clone()))
        }
    }
}

pub fn fit(step: &mut Step) -> Result<()> {
    reported::fit(step)?;
    settle(step, |_| {})
}

pub fn shows(view: &mut View) {
    view.mine_mut::<State>().held_up = fetching::held_up(view);
    let (index, state) = (view.index(), view.mine::<State>());
    let sources = shown(&index.state, &index.github, &state.sources, state);
    if index.skill_sources != sources {
        view.show(News::SkillSources { sources });
    }
}

pub fn requests_changed(view: &mut View) {
    match view.read(adding::requested) {
        Ok(requested) if requested != view.mine::<State>().requested => {
            view.mine_mut::<State>().requested = requested;
            shows(view);
        }
        Ok(_) => {}
        Err(error) => {
            meh_telemetry::report!(error, "couldn't read which skills are asked for");
        }
    }
}

pub fn follow(view: &mut View) {
    polling::follow(view);
    fetching::follow(view);
    distribution::sync_all_devices(view);
    shows(view);
}

pub fn repository_ids(view: &View) -> impl Iterator<Item = u64> {
    let sources = view.mine::<State>().sources.values();
    sources.filter_map(|its| Some(its.at.as_ref()?.id))
}

pub fn github_changed(view: &mut View) {
    follow(view);
    polling::all_of_github_again(view);
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    reported::forget_devices(step, gone)?;
    let gone = gone.to_vec();
    step.change(move |state: &mut State| {
        state
            .last_sent_skills
            .retain(|device, _| !gone.contains(device));
        state.device_skills.forget(&gone);
    });
    Ok(())
}

pub fn connected(view: &mut View, worker: DeviceId) {
    view.mine_mut::<State>().last_sent_skills.remove(&worker);
    distribution::sync_device(view, worker);
}

fn mark_now(view: &View, from: &SkillOrigin, source: &Source) -> Option<String> {
    match whose(from) {
        Some(whose) => (view.mine::<State>().provider.says)(view, whose)?.mark,
        None => source.at.as_ref()?.mark(&view.index().github),
    }
}

fn is_as_it_says(view: &View, from: &SkillOrigin, source: &Source) -> bool {
    !source.mark.is_empty() && mark_now(view, from, source).as_ref() == Some(&source.mark)
}

impl State {
    fn wanted_places(&self) -> BTreeSet<Place> {
        let mut all = BTreeSet::new();
        for (from, source) in &self.sources {
            for entry in source.entries.values() {
                let in_use = entry.in_use.iter();
                all.extend(in_use.map(|its| Place::approved(from, &its.is.sum)));
                let coming = entry.coming.iter();
                all.extend(coming.map(|its| Place::newest(from, &source.mark, &its.is.sum)));
            }
            let listed = source.listed.iter().flat_map(|its| its.skills.values());
            all.extend(listed.map(|its| Place::newest(from, &source.mark, &its.sum)));
        }
        all
    }
}
