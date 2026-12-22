mod archive;
mod brought;
mod looking;
mod packs;
mod reading;
mod requests;
mod store;
#[cfg(test)]
mod tests;
mod there;

use crate::{
    gateway::{
        Result, Step, View,
        base::{
            Tx,
            work::{Every, Job},
        },
        shared::access::is_for,
    },
    packs::about::shortened,
};
use meh_link::api::{
    Index, KnownSkill, KnownSkills, News, order,
    work::{Key, Kind},
};
use meh_proto::{id::DeviceId, skills::Picked};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

pub use packs::pack_for;
pub use requests::{check, look_now, routes};
pub use store::{NOTHING_FROM_CONNECTORS, NOTHING_PERSONAL, WITHOUT_MARKS};

const OPEN: Duration = Duration::from_secs(5 * 60);
const CLOSED: Duration = Duration::from_secs(60 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(15 * 60);
const LONGEST_TIDY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Version {
    name: String,
    commit: String,
    sum: String,
    is_yours: bool,
    has_whole_abouts: bool,
    skills: BTreeMap<String, Skill>,
    waiting: BTreeSet<String>,
    waits_for: BTreeMap<String, String>,
    waiting_ms: u64,
    since_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Skill {
    about: String,
    sum: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Newest {
    is: Option<Version>,
    as_of_ms: u64,
    refused: Option<Refused>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Refused {
    commit: String,
    why: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Known {
    in_use: BTreeMap<String, Version>,
    newest: BTreeMap<String, Newest>,
}

type Packs = BTreeMap<String, String>;
type Abouts = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    known: Known,
    coming: BTreeSet<String>,
    folder: PathBuf,
    tidied: Option<BTreeSet<String>>,
    told: BTreeMap<DeviceId, (Packs, Abouts)>,
    lists: there::Lists,
    brought: brought::Brought,
}

pub fn load(tx: &Tx, home: &Path) -> Result<State> {
    Ok(State {
        known: store::known(tx)?,
        brought: brought::Brought::load(tx)?,
        folder: home.join("skills/packs"),
        ..State::default()
    })
}

fn key(repository: &str) -> Key {
    Key::new(Kind::Skills, repository)
}

fn tidying() -> Key {
    Key::new(Kind::SkillPacks, "")
}

fn changed(before: &Version, now: &Version, picked: &Picked) -> BTreeSet<String> {
    let names: BTreeSet<_> = before.skills.keys().chain(now.skills.keys()).collect();
    let sum =
        |version: &Version, name: &String| version.skills.get(name).map(|skill| skill.sum.clone());
    let matters = |name: &String| picked.has(name) || before.waiting.contains(name);
    let differs = |name: &&String| matters(name) && sum(before, name) != sum(now, name);
    names.into_iter().filter(differs).cloned().collect()
}

fn sum_of(version: &Version, name: &str) -> (String, String) {
    let its = version.skills.get(name);
    (
        name.to_owned(),
        its.map(|its| its.sum.clone()).unwrap_or_default(),
    )
}

fn decide(
    before: Option<&Version>,
    newest: &Version,
    picked: &Picked,
    is_automatic: bool,
) -> Version {
    let takes_it = newest.is_yours && is_automatic;
    let Some(before) = before.filter(|_| !takes_it) else {
        return newest.clone();
    };
    let waiting = changed(before, newest, picked);
    match waiting.is_empty() {
        true => newest.clone(),
        false => Version {
            waits_for: waiting.iter().map(|name| sum_of(newest, name)).collect(),
            waiting,
            ..before.clone()
        },
    }
}

fn since(had: Option<&Version>, version: Version, picked: &Picked, now_ms: u64) -> Version {
    let same = had.filter(|had| changed(had, &version, picked).is_empty());
    let waits_for_same = had.filter(|had| had.waits_for == version.waits_for);
    Version {
        waiting_ms: match version.waiting.is_empty() {
            true => 0,
            false => waits_for_same.map_or(now_ms, |had| had.waiting_ms),
        },
        since_ms: same.map_or(now_ms, |had| had.since_ms),
        ..version
    }
}

fn shown(version: &Version, newest: &str, is_coming: bool) -> KnownSkills {
    let skills = version.skills.iter().map(|(name, skill)| KnownSkill {
        name: name.clone(),
        about: shortened(&skill.about),
    });
    let gone = version.waits_for.iter().filter(|(_, sum)| sum.is_empty());
    KnownSkills {
        name: version.name.clone(),
        commit: version.commit.clone(),
        skills: skills.collect(),
        changed: version.waiting.iter().cloned().collect(),
        gone: gone.map(|(name, _)| name.clone()).collect(),
        newest: newest.to_owned(),
        updated_ms: version.since_ms,
        changed_ms: version.waiting_ms,
        is_coming,
    }
}

impl Known {
    fn shown<'a>(
        &self,
        repositories: impl Iterator<Item = &'a String>,
        coming: &BTreeSet<String>,
    ) -> BTreeMap<String, KnownSkills> {
        let shown = repositories.map(|repository| {
            let newest = self.newest.get(repository).and_then(|its| its.is.as_ref());
            let its = self.in_use.get(repository).map(|its| {
                let newest = newest.map_or(&*its.commit, |newest| &*newest.commit);
                shown(its, newest, coming.contains(repository))
            });
            (repository.clone(), its.unwrap_or_default())
        });
        shown.collect()
    }

    fn packs(&self) -> BTreeSet<String> {
        let newest = self.newest.values().filter_map(|its| its.is.as_ref());
        let all = self.in_use.values().chain(newest);
        all.map(|version| version.sum.clone()).collect()
    }
}

fn settle(step: &mut Step, change: impl FnOnce(&mut Known)) -> Result<()> {
    let before = &step.mine::<State>().known;
    let mut known = before.clone();
    change(&mut known);
    let listed = &step.settings().skills;
    let unread = step.unread_skills();
    let is_automatic = !step.settings().no_updates;
    let is_there = |its: &String| listed.contains_key(its) || unread.contains(its);
    known.newest.retain(|its, _| is_there(its));
    known.in_use.retain(|its, _| is_there(its));
    for (repository, its) in listed {
        let newest = known.newest.get(repository);
        let Some(newest) = newest.and_then(|its| its.is.as_ref()) else {
            continue;
        };
        let version = decide(
            known.in_use.get(repository),
            newest,
            &its.picked,
            is_automatic,
        );
        let had = before.in_use.get(repository);
        let version = since(had, version, &its.picked, step.now_ms());
        known.in_use.insert(repository.clone(), version);
    }
    let shown = known.shown(listed.keys(), &step.mine::<State>().coming);
    if known != *before {
        store::put(step.tx(), before, &known)?;
        step.change(move |state: &mut State| state.known = known);
    }
    if step.index().skills != shown {
        step.show(News::Skills { skills: shown });
    }
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<()> {
    brought::fit(step)?;
    settle(step, |_| {})
}

pub fn show(view: &mut View) {
    let (index, state) = (view.index(), view.mine::<State>());
    let skills = state.known.shown(index.state.skills.keys(), &state.coming);
    view.show(News::Skills { skills });
    follow(view);
}

fn with_coming(index: &Index, repository: &str, is_coming: bool) -> Option<News> {
    let its = index.skills.get(repository)?;
    if its.is_coming == is_coming {
        return None;
    }
    let mut skills = index.skills.clone();
    skills.get_mut(repository)?.is_coming = is_coming;
    Some(News::Skills { skills })
}

fn comes(step: &mut Step, repository: String) {
    if let Some(news) = with_coming(step.index(), &repository, true) {
        step.show(news);
        step.change(move |state: &mut State| {
            state.coming.insert(repository);
        });
    }
}

pub fn has_looked(view: &mut View, repository: &str) {
    view.mine_mut::<State>().coming.remove(repository);
    if let Some(news) = with_coming(view.index(), repository, false) {
        view.show(news);
    }
}

pub fn follow(view: &mut View) {
    let every = Every {
        open: Some(if is_signed_in(view) { OPEN } else { CLOSED }),
        closed: Some(CLOSED),
    };
    let known = &view.mine::<State>().known;
    let looks = view.index().state.skills.keys().map(|repository| {
        let newest = known.newest.get(repository);
        Job {
            key: key(repository),
            every,
            last_ms: newest
                .filter(|its| its.refused.is_none())
                .map(|its| its.as_of_ms),
            limit: LONGEST_LOOK,
            is_shown: true,
        }
    });
    let looks: Vec<_> = looks.collect();
    let wanted = looks.iter().map(|job| job.key.clone()).collect();
    view.work(|work| {
        work.keep_only(Kind::Skills, &wanted);
        for job in looks {
            work.want(job, looking::look);
        }
        let tidy = Job {
            key: tidying(),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST_TIDY,
            is_shown: false,
        };
        work.want(tidy, packs::tidy);
    });
    changed_versions(view);
}

pub fn github_changed(view: &mut View) {
    follow(view);
    let all: Vec<_> = view.index().state.skills.keys().cloned().collect();
    view.work(|work| all.iter().for_each(|its| work.again(&key(its))));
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

fn is_signed_in(view: &View) -> bool {
    let github = &view.index().github;
    github.who.is_some() && !github.is_over
}

fn changed_versions(view: &mut View) {
    for worker in view.linked() {
        tell(view, worker);
    }
    let state = view.mine::<State>();
    if state.tidied.as_ref() != Some(&state.known.packs()) {
        view.work(|work| work.again(&tidying()));
    }
}

pub fn connected(view: &mut View, worker: DeviceId) {
    view.mine_mut::<State>().told.remove(&worker);
    tell(view, worker);
}

fn tell(view: &mut View, worker: DeviceId) {
    let packs = packs_for(view, worker);
    let its = (packs.clone(), abouts_of(view, packs.keys()));
    let told = &mut view.mine_mut::<State>().told;
    if told.get(&worker) != Some(&its) {
        told.insert(worker, its.clone());
        let (packs, skills) = its;
        view.send(worker, order::Skills { packs, skills });
    }
}

fn abouts_of<'a>(view: &View, repositories: impl Iterator<Item = &'a String>) -> Abouts {
    let (listed, known) = (&view.index().state.skills, &view.mine::<State>().known);
    let abouts = repositories.filter_map(|repository| {
        let picked = &listed.get(repository)?.picked;
        let skills = known.in_use.get(repository)?.skills.iter();
        let on = skills.filter(|(name, _)| picked.has(name));
        let on = on.map(|(name, skill)| (name.clone(), skill.about.clone()));
        Some((repository.clone(), on.collect()))
    });
    abouts.collect()
}

fn packs_for(view: &View, worker: DeviceId) -> Packs {
    let state = &view.index().state;
    let projects = state.projects.keys().copied();
    let its = projects.filter(|project| is_for(state, worker, *project));
    let wanted: BTreeSet<_> = its
        .flat_map(|project| state.skills_for(project))
        .map(|(repository, _)| repository)
        .collect();
    let in_use = view.mine::<State>().known.in_use.iter();
    let in_use = in_use.filter(|(_, version)| !version.commit.is_empty());
    let its = in_use.filter(|(repository, _)| wanted.contains(repository.as_str()));
    its.map(|(repository, version)| (repository.clone(), version.sum.clone()))
        .collect()
}
