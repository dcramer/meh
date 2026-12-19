mod archive;
mod looking;
mod packs;
mod requests;
mod store;
#[cfg(test)]
mod tests;
mod there;

use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        work::{Every, Job},
    },
    shared::access::is_for,
};
use meh_link::api::{
    KnownSkill, KnownSkills, News, order,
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
pub use requests::{check_now, routes, update};
pub use store::WITHOUT_MARKS;
pub use there::there;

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
    skills: BTreeMap<String, Skill>,
    waiting: BTreeSet<String>,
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    known: Known,
    folder: PathBuf,
    tidied: Option<BTreeSet<String>>,
    told: BTreeMap<DeviceId, Packs>,
    lists: there::Lists,
}

pub fn load(tx: &Tx, home: &Path) -> Result<State> {
    Ok(State {
        known: store::known(tx)?,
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

fn decide(before: Option<&Version>, newest: &Version, picked: &Picked) -> Version {
    let Some(before) = before.filter(|_| !newest.is_yours) else {
        return newest.clone();
    };
    let waiting = changed(before, newest, picked);
    match waiting.is_empty() {
        true => newest.clone(),
        false => Version {
            waiting,
            ..before.clone()
        },
    }
}

fn since(had: Option<&Version>, version: Version, picked: &Picked, now_ms: u64) -> Version {
    let same = had.filter(|had| changed(had, &version, picked).is_empty());
    Version {
        since_ms: same.map_or(now_ms, |had| had.since_ms),
        ..version
    }
}

fn shown(version: &Version, newest: &str) -> KnownSkills {
    let skills = version.skills.iter().map(|(name, skill)| KnownSkill {
        name: name.clone(),
        about: skill.about.clone(),
    });
    KnownSkills {
        name: version.name.clone(),
        commit: version.commit.clone(),
        skills: skills.collect(),
        changed: version.waiting.iter().cloned().collect(),
        newest: newest.to_owned(),
        updated_ms: version.since_ms,
        ..KnownSkills::default()
    }
}

impl Known {
    fn shown<'a>(
        &self,
        repositories: impl Iterator<Item = &'a String>,
        before: &BTreeMap<String, KnownSkills>,
    ) -> BTreeMap<String, KnownSkills> {
        let shown = repositories.map(|repository| {
            let newest = self.newest.get(repository).and_then(|its| its.is.as_ref());
            let its = self.in_use.get(repository).map(|its| {
                let newest = newest.map_or(&*its.commit, |newest| &*newest.commit);
                shown(its, newest)
            });
            let before = before.get(repository).cloned().unwrap_or_default();
            let its = KnownSkills {
                trouble: before.trouble,
                checked_ms: before.checked_ms,
                ..its.unwrap_or_default()
            };
            (repository.clone(), its)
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
    known.newest.retain(|its, _| listed.contains_key(its));
    known.in_use.retain(|its, _| listed.contains_key(its));
    for (repository, its) in listed {
        let newest = known.newest.get(repository);
        let Some(newest) = newest.and_then(|its| its.is.as_ref()) else {
            continue;
        };
        let version = decide(known.in_use.get(repository), newest, &its.picked);
        let had = before.in_use.get(repository);
        let version = since(had, version, &its.picked, step.now_ms());
        known.in_use.insert(repository.clone(), version);
    }
    let shown = known.shown(listed.keys(), &step.index().skills);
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
    settle(step, |_| {})
}

pub fn show(view: &mut View) {
    let (index, state) = (view.index(), view.mine::<State>());
    let skills = state.known.shown(index.state.skills.keys(), &index.skills);
    view.show(News::Skills { skills });
    follow(view);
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
    tell_older_apps(view);
}

pub fn github_changed(view: &mut View) {
    follow(view);
    let all: Vec<_> = view.index().state.skills.keys().cloned().collect();
    view.work(|work| all.iter().for_each(|its| work.again(&key(its))));
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) {
    let gone = gone.to_vec();
    step.change(move |state: &mut State| {
        state.told.retain(|device, _| !gone.contains(device));
        state.lists.forget(&gone);
    });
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
    let told = &mut view.mine_mut::<State>().told;
    if told.get(&worker) != Some(&packs) {
        told.insert(worker, packs.clone());
        view.send(worker, order::Skills { packs });
    }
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
    let its = in_use.filter(|(repository, _)| wanted.contains(repository.as_str()));
    its.map(|(repository, version)| (repository.clone(), version.sum.clone()))
        .collect()
}

pub fn tell_older_apps(view: &mut View) {
    let mut skills = view.index().skills.clone();
    let mut checked_ms = BTreeMap::new();
    let mut has_news = false;
    for (repository, known) in &mut skills {
        let doing = view.index().work.get(&key(repository));
        let Some(doing) = doing.filter(|doing| doing.since_ms.is_none()) else {
            continue;
        };
        has_news |= known.trouble != doing.trouble;
        known.trouble.clone_from(&doing.trouble);
        let last_ms = doing.last_ms.unwrap_or_default();
        if known.checked_ms != last_ms {
            known.checked_ms = last_ms;
            checked_ms.insert(repository.clone(), last_ms);
        }
    }
    if has_news {
        view.show(News::Skills { skills });
    } else if !checked_ms.is_empty() {
        view.show(News::SkillsChecked { checked_ms });
    }
}
