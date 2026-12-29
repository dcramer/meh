#[cfg(test)]
mod tests;

use super::{
    Followed, LONGEST_LOOK, Program, State,
    finding::{From, Newest},
    look,
};
use crate::{
    gateway::{
        Gateway, Result, Step, View,
        base::{
            Tx,
            stored_values::{ValueKind, load_all, set},
        },
        shared::{access::Caller, api::asks},
    },
    now_ms,
};
use meh_daemon_common::{
    agent_releases::{allowed_version, check_system, follows_npm_latest, oldest_supported},
    native_agents::uses_adapter,
};
use meh_link::{
    answer::Failure,
    api::{
        NewestAgent, News, WorkerInfo,
        agents::{AgentFile, AskForAgent},
        for_worker, order,
    },
    release::Version,
    shared,
};
use meh_proto::{
    extension::{Installed, SINCE_NPM},
    id::DeviceId,
    profile::Harness,
    system::System,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::task::JoinSet;

const FIRST_LOOK: Duration = Duration::from_secs(10);
const JUST_NOW: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(30);
const NOT_KNOWN: &str = "couldn't find out which one is the newest";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Found {
    version: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    elsewhere: BTreeMap<String, String>,
    mark: String,
    at_ms: u64,
}

struct Trouble {
    mark: String,
    why: String,
}

pub(super) struct Known {
    found: BTreeMap<Harness, Found>,
    trouble: BTreeMap<Harness, Trouble>,
}

impl Known {
    pub fn load(tx: &Tx) -> Result<Self> {
        Ok(Self {
            found: load_all(tx, ValueKind::FoundAgent)?,
            trouble: BTreeMap::new(),
        })
    }

    fn of(&self, of: Harness, mark: &str) -> Option<&Found> {
        self.found.get(&of).filter(|its| its.mark == mark)
    }

    pub fn version(&self, of: Harness, mark: &str) -> Option<Version> {
        self.of(of, mark)?.version.parse().ok()
    }
}

type Versions = BTreeMap<String, String>;

fn brought(state: &shared::State, of: Harness) -> Option<Installed> {
    let its = state.extensions.get(of.slug())?;
    its.agent_with_an_adapter()?.program
}

pub(super) fn followed(state: &shared::State, of: Harness) -> Option<Followed> {
    let (from, mark) = match uses_adapter(of) {
        false => (From::TheNewest(of), format!("agent {of}")),
        true => {
            let Installed { since, npm } = brought(state, of)?;
            let npm = npm?;
            let at = serde_json::to_string(&npm).ok()?;
            let mark = format!("agent {of} {at} {since}");
            (From::Npm { npm, since }, mark)
        }
    };
    Some(Followed {
        program: Program::Agent(of),
        from,
        mark,
    })
}

pub(super) fn used(view: &View) -> BTreeSet<Harness> {
    let index = view.index();
    let profiles = index.state.profiles.values();
    let has_a_profile: BTreeSet<_> = profiles.map(|profile| profile.harness).collect();
    let is_installed = |of: &Harness| {
        let mut workers = index.workers.values();
        workers.any(|info| info.agents.versions.contains_key(of.reported_as()))
    };
    let is_used = |of: &Harness| {
        has_a_profile.contains(of) || is_installed(of) || index.state.wants_agent(*of)
    };
    index.state.agents_on().filter(is_used).collect()
}

fn is_there_now(view: &View, of: Harness) -> NewestAgent {
    let (state, settings) = (view.mine::<State>(), &view.index().state);
    let most = state.most.agents.get(&of).copied();
    let its = followed(settings, of);
    let mark = its.as_ref().map(|its| &*its.mark).unwrap_or_default();
    let found = state.agents.of(of, mark);
    let trouble = state.agents.trouble.get(&of);
    let trouble = trouble.filter(|its| its.mark == mark);
    let trouble = trouble.map(|its| its.why.clone());
    if uses_adapter(of) {
        let is_past = its.is_some_and(|its| its.is_past(state, its.found(state, settings)));
        let found = found.filter(|_| !is_past);
        let since = || brought(settings, of).map(|its| its.since);
        let version = found.map(|its| its.version.clone()).or_else(since);
        return NewestAgent {
            version: version.unwrap_or_default(),
            as_of_ms: found.map(|its| its.at_ms).unwrap_or_default(),
            trouble,
            ..NewestAgent::default()
        };
    }
    let offered = |is: &str| {
        let is = is.parse().ok();
        let version = is.and_then(|is| allowed_version(of, is, most, oldest_supported(of)).ok());
        version.as_ref().map(Version::to_string).unwrap_or_default()
    };
    let elsewhere = found.into_iter().flat_map(|its| &its.elsewhere);
    NewestAgent {
        version: found.map(|its| offered(&its.version)).unwrap_or_default(),
        elsewhere: elsewhere
            .map(|(system, is)| (system.clone(), offered(is)))
            .collect(),
        as_of_ms: found.map(|its| its.at_ms).unwrap_or_default(),
        trouble,
    }
}

fn shown(view: &View) -> BTreeMap<String, NewestAgent> {
    let (known, state) = (&view.mine::<State>().agents, &view.index().state);
    let used = used(view);
    let is_shown = |of: &Harness| {
        let looked_for = known.found.contains_key(of) || known.trouble.contains_key(of);
        let comes_with_one = uses_adapter(*of) && used.contains(of);
        (looked_for || comes_with_one) && followed(state, *of).is_some()
    };
    let all = state.agents_on().filter(is_shown);
    all.map(|of| (of.reported_as().to_owned(), is_there_now(view, of)))
        .collect()
}

fn versions(all: &BTreeMap<String, NewestAgent>, info: &WorkerInfo) -> Versions {
    let known = all.iter().filter(|(_, its)| !its.on(info).is_empty());
    known
        .map(|(name, its)| (name.clone(), its.on(info).to_owned()))
        .collect()
}

pub(super) fn show(view: &mut View) {
    let newest_agents = shown(view);
    let index = view.index();
    let before = &index.newest_agents;
    if *before == newest_agents {
        return;
    }
    let is_news = |worker: &DeviceId| {
        let info = index.workers.get(worker);
        info.is_some_and(|info| versions(before, info) != versions(&newest_agents, info))
    };
    let mut told = view.linked();
    told.retain(is_news);
    view.show(News::NewestAgents { newest_agents });
    for worker in told {
        tell(view, worker);
    }
}

pub fn tell(view: &mut View, worker: DeviceId) {
    let index = view.index();
    let info = index.workers.get(&worker).cloned().unwrap_or_default();
    let mut newest = versions(&index.newest_agents, &info);
    if view.links_as(worker).knows_extensions < SINCE_NPM {
        let needs_npm = |of: &str| {
            let its = Harness::reported(of).and_then(|of| brought(&index.state, of));
            let npm = its.and_then(|its| its.npm);
            npm.is_some_and(|npm| !npm.is_made_for_a_system())
        };
        newest.retain(|of, _| !needs_npm(of));
    }
    view.send(worker, order::NewestAgents { newest });
}

pub(super) fn keeps(
    step: &mut Step,
    of: Harness,
    mark: &str,
    newest: Option<Newest>,
) -> Result<()> {
    let settings = step.settings();
    let all = &step.mine::<State>().agents.found;
    let is_gone = |of: &Harness| uses_adapter(*of) && brought(settings, *of).is_none();
    let gone: Vec<_> = all.keys().copied().filter(is_gone).collect();
    let before = all.get(&of).filter(|its| its.mark == mark);
    let mut elsewhere = before.map(|its| its.elsewhere.clone()).unwrap_or_default();
    let since = || brought(settings, of).map(|its| its.since);
    let newest = newest.unwrap_or_default();
    elsewhere.extend(newest.elsewhere);
    let version = Some(newest.version).filter(|its| !its.is_empty());
    let found = Found {
        version: version.or_else(since).unwrap_or_default(),
        elsewhere,
        mark: mark.to_owned(),
        at_ms: step.now_ms(),
    };
    for gone in &gone {
        set(step.tx(), ValueKind::FoundAgent, gone, None::<&Found>)?;
    }
    set(step.tx(), ValueKind::FoundAgent, &of, Some(&found))?;
    step.change(move |state: &mut State| {
        let all = &mut state.agents.found;
        all.retain(|of, _| !gone.contains(of));
        all.insert(of, found);
    });
    Ok(())
}

pub(super) fn looked(view: &mut View, of: Harness, mark: &str, why: Option<String>) {
    let now = followed(&view.index().state, of);
    if now.is_none_or(|its| its.mark != mark) {
        return;
    }
    let trouble = &mut view.mine_mut::<State>().agents.trouble;
    let mark = mark.to_owned();
    match why {
        Some(why) => drop(trouble.insert(of, Trouble { mark, why })),
        None => trouble.retain(|its, had| *its != of || had.mark != mark),
    }
    show(view);
}

#[cfg(test)]
pub fn newest_is(view: &mut View, of: Harness, version: Option<&str>) {
    let its = followed(&view.index().state, of).unwrap();
    let found = &mut view.mine_mut::<State>().agents.found;
    match version {
        None => drop(found.remove(&of)),
        Some(version) => {
            let its = Found {
                version: version.to_owned(),
                elsewhere: BTreeMap::new(),
                mark: its.mark,
                at_ms: 1,
            };
            found.insert(of, its);
        }
    }
    show(view);
}

pub(super) async fn check(gateway: &Gateway, of: Harness) -> NewestAgent {
    let asked = gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        let its = followed(&view.index().state, of)?;
        let known = view.mine::<State>().agents.of(of, &its.mark);
        let oldest = now.saturating_sub(JUST_NOW.as_millis() as u64);
        let is_new = |its: &&Found| its.at_ms > oldest && its.at_ms <= now;
        if !uses_adapter(of) && known.filter(is_new).is_some() {
            return None;
        }
        let (key, is_used) = (its.key(), used(&view).contains(&of));
        let once = look(gateway.clone(), its);
        Some(view.work(|work| match is_used {
            true => work.now(&key, now),
            false => work.once(key, LONGEST_LOOK, async { once.await.map(drop) }, now),
        }))
    });
    if let Some(asked) = asked {
        let _ = asked.ends().await;
    }
    gateway.with(|core| is_there_now(&core.view(), of))
}

pub async fn check_all(gateway: &Gateway) -> BTreeMap<String, NewestAgent> {
    let used = gateway.with(|core| used(&core.view()));
    let mut looks = JoinSet::new();
    for of in used {
        let gateway = gateway.clone();
        looks.spawn(async move { (of.reported_as().to_owned(), check(&gateway, of).await) });
    }
    looks.join_all().await.into_iter().collect()
}

async fn first_look(gateway: &Gateway, its: Followed) {
    let running = gateway.with(|core| core.view().work(|work| work.joins(&its.key())));
    let looks = async {
        match running {
            Some(running) => drop(running.ends().await),
            None => drop(look(gateway.clone(), its).await),
        }
    };
    let _ = tokio::time::timeout(FIRST_LOOK, looks).await;
}

async fn find_added(
    gateway: &Gateway,
    asked: &AskForAgent,
) -> std::result::Result<AgentFile, String> {
    let of = asked.harness;
    let known = || {
        gateway.with(|core| {
            let view = core.view();
            let state = &view.index().state;
            (brought(state, of), is_there_now(&view, of))
        })
    };
    let (mut says, mut newest) = known();
    if newest.as_of_ms == 0 {
        if let Some(its) = gateway.with(|core| followed(&core.view().index().state, of)) {
            first_look(gateway, its).await;
        }
        (says, newest) = known();
    }
    let says = says.ok_or_else(|| NOT_KNOWN.to_owned())?;
    let system = &*asked.system;
    let lacks = || format!("{} has none for {system}", of.name());
    let on = System::named(system);
    let has_one = says
        .npm
        .as_ref()
        .zip(on)
        .and_then(|(npm, on)| npm.package(on));
    has_one.ok_or_else(lacks)?;
    let is = newest.version.parse();
    let is = is.map_err(|()| NOT_KNOWN.to_owned())?;
    let sources = gateway.with(|core| core.view().mine::<State>().sources.clone());
    let file = sources.npm_file(&says, is, system).await;
    file.map_err(|error| error.to_string())
}

async fn find(gateway: &Gateway, asked: AskForAgent) -> std::result::Result<AgentFile, String> {
    let of = asked.harness;
    check_system(&asked.system).map_err(|error| error.to_string())?;
    if uses_adapter(of) {
        return find_added(gateway, &asked).await;
    }
    let checked = match follows_npm_latest(of) {
        true => Some(check(gateway, of).await),
        false => None,
    };
    let (sources, known, most) = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let known = state.agents.found.get(&of);
        let known = known.and_then(|its| its.version.parse().ok());
        let most = state.most.agents.get(&of).copied();
        (state.sources.clone(), known, most)
    });
    if let Some(checked) = checked.filter(|_| known.is_none()) {
        return Err(checked.trouble.unwrap_or_else(|| NOT_KNOWN.to_owned()));
    }
    let file = sources.file(&asked, known, most).await;
    file.map_err(|error| error.to_string())
}

pub async fn file(gateway: &Gateway, asked: AskForAgent) -> Result<AgentFile> {
    let found = tokio::time::timeout(LONGEST_LOOK, find(gateway, asked)).await;
    let found = found.unwrap_or_else(|_| Err(NOT_KNOWN.to_owned()));
    Ok(found.map_err(Failure::from)?)
}

fn behind_with(view: &View, of: Harness) -> Vec<DeviceId> {
    let index = view.index();
    let workers = index.workers.keys().copied();
    let can_update = |id: &DeviceId| {
        index
            .device(*id)
            .agent(of)
            .is_some_and(|its| its.can_update)
    };
    workers.filter(can_update).collect()
}

pub(super) async fn update(
    gateway: &Gateway,
    caller: &Caller,
    of: Harness,
    only_on: Option<&[DeviceId]>,
) -> BTreeMap<DeviceId, String> {
    check(gateway, of).await;
    let mut behind = gateway.with(|core| behind_with(&core.view(), of));
    behind.retain(|id| only_on.is_none_or(|only| only.contains(id)));
    let mut problems = BTreeMap::new();
    for worker in behind {
        let update = for_worker::UpdateAgent { harness: of };
        let asked = asks(gateway, caller, worker, update, PATIENCE).await;
        if let Err(problem) = asked {
            problems.insert(worker, problem.to_string());
        }
    }
    problems
}
