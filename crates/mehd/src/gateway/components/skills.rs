mod brought;
mod copies;
mod fetching;
mod from_github;
mod handing;
mod looking;
mod model;
mod older;
mod provider;
mod reading;
mod repository_files;
mod requests;
mod shown;
mod store;
#[cfg(test)]
pub mod tests;
mod there;

use self::{
    copies::{Copies, Place},
    model::Source,
};
use crate::gateway::{GatewayError, Result, Step, View, base::Tx, shared::sign_ins};
use meh_link::{
    api::{News, github::GitHub, order::GivenSkill, skill_sources::SkillSource},
    shared::{self, SkillsFrom, Whose},
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

pub use handing::skill_for;
pub use looking::follows_a_connector;
pub use older::INTO_ONE_SYSTEM;
pub use provider::{Fetching, Provider, Says, Unhad};
pub use requests::{check, look_now, routes};
pub use store::{NOTHING_FROM_CONNECTORS, NOTHING_PERSONAL, WITHOUT_MARKS};

type Sources = BTreeMap<SkillsFrom, Arc<Source>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    sources: Sources,
    copies: Copies,
    provider: Provider,
    said: BTreeMap<SkillsFrom, Says>,
    lacked: BTreeMap<SkillsFrom, Vec<fetching::Lacks>>,
    held_up: fetching::HeldUp,
    told: BTreeMap<DeviceId, Vec<GivenSkill>>,
    lists: there::Lists,
    brought: brought::Brought,
}

impl State {
    fn name_at_github(&self, from: &SkillsFrom) -> Option<String> {
        let at = self.sources.get(from)?.at.as_ref()?;
        (!at.name.is_empty()).then(|| at.name.clone())
    }
}

pub fn load(tx: &Tx, home: &Path, provider: Provider) -> Result<State> {
    older::take_over(tx, home)?;
    Ok(State {
        sources: store::sources(tx)?,
        copies: Copies::load(home)?,
        brought: brought::Brought::load(tx)?,
        provider,
        ..State::default()
    })
}

fn refused(why: impl Into<String>) -> GatewayError {
    GatewayError::Worker(why.into().into())
}

fn whose(from: &SkillsFrom) -> Option<Whose> {
    match from {
        SkillsFrom::Connector(whose) => Some(*whose),
        SkillsFrom::Repository(_) => None,
    }
}

fn is_there(step: &Step, from: &SkillsFrom) -> bool {
    step.settings().has_source(from)
        || match from {
            SkillsFrom::Repository(repository) => step.unread_skills().contains(repository),
            SkillsFrom::Connector(whose) => step.unread().contains(whose),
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
    let before = step.mine::<State>().sources.clone();
    let mut all = before.clone();
    change(&mut all);
    all.retain(|from, _| is_there(step, from));
    for repository in step.settings().skills.keys() {
        let from = SkillsFrom::Repository(repository.clone());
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
    }
    let held_up = &step.mine::<State>().held_up;
    let shown = shown(step.settings(), &step.index().github, &all, held_up);
    if step.index().skill_sources != shown {
        step.show(News::SkillSources { sources: shown });
    }
    Ok(())
}

fn change_one(all: &mut Sources, from: &SkillsFrom, change: impl FnOnce(&mut Source)) {
    change(Arc::make_mut(all.entry(from.clone()).or_default()));
}

fn shown(
    settings: &shared::State,
    github: &GitHub,
    all: &Sources,
    held_up: &fetching::HeldUp,
) -> Vec<SkillSource> {
    let mut wanted: BTreeMap<_, shown::WantedSince> = BTreeMap::new();
    for (from, id, asked) in settings.wanted_skills() {
        let its = wanted.entry(from).or_default();
        its.insert(id.to_owned(), asked.at_ms);
    }
    let none = shown::WantedSince::new();
    let each = all.iter().filter_map(|(from, source)| {
        let name = name(settings, from, source)?;
        let wanted = wanted.get(from).unwrap_or(&none);
        Some(SkillSource {
            lacks_its_account: source.lacks_its_account(github),
            ..source.shown(from.clone(), name, wanted, held_up.get(from))
        })
    });
    shown::in_order(each.collect())
}

fn name(settings: &shared::State, from: &SkillsFrom, source: &Source) -> Option<String> {
    match from {
        SkillsFrom::Connector(whose) => sign_ins::name(settings, *whose).ok(),
        SkillsFrom::Repository(repository) => {
            settings.skills.get(repository)?;
            let known = source.at.as_ref().map(|at| at.name.clone());
            Some(known.unwrap_or_else(|| repository.clone()))
        }
    }
}

pub fn fit(step: &mut Step) -> Result<()> {
    brought::fit(step)?;
    settle(step, |_| {})
}

pub fn shows(view: &mut View) {
    view.mine_mut::<State>().held_up = fetching::held_up(view);
    let (index, state) = (view.index(), view.mine::<State>());
    let sources = shown(&index.state, &index.github, &state.sources, &state.held_up);
    if index.skill_sources != sources {
        view.show(News::SkillSources { sources });
    }
}

pub fn follow(view: &mut View) {
    looking::follow(view);
    fetching::follow(view);
    handing::tell_everyone(view);
    shows(view);
}

pub fn github_changed(view: &mut View) {
    follow(view);
    looking::all_of_github_again(view);
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    brought::forget_devices(step, gone)?;
    let gone = gone.to_vec();
    step.change(move |state: &mut State| {
        state.told.retain(|device, _| !gone.contains(device));
        state.lists.forget(&gone);
    });
    Ok(())
}

pub fn connected(view: &mut View, worker: DeviceId) {
    view.mine_mut::<State>().told.remove(&worker);
    handing::tell(view, worker);
}

fn mark_now(view: &View, from: &SkillsFrom, source: &Source) -> Option<String> {
    match whose(from) {
        Some(whose) => (view.mine::<State>().provider.says)(view, whose)?.mark,
        None => source.at.as_ref()?.mark(&view.index().github),
    }
}

fn is_as_it_says(view: &View, from: &SkillsFrom, source: &Source) -> bool {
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
