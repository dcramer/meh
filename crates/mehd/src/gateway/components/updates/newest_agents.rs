use super::State;
use crate::{
    gateway::{
        Gateway, Result, View,
        base::work::{Did, Every, Job, Next},
        shared::{access::Caller, api::asks},
    },
    harness::has_an_adapter,
    install::{
        Sources, knows_system,
        npm::Lists,
        oldest, on_offer,
        published::{Rule, newest as newest_at_github},
        takes_npms_latest,
    },
    now_ms,
};
use meh_link::{
    answer::Failure,
    api::{
        NewestAgent, News, WorkerInfo,
        agents::{AgentFile, AskForAgent},
        for_worker, order,
        work::{Key, Kind},
    },
    release::Version,
    shared,
};
use meh_proto::{
    extension::{Download, Installed, Published},
    id::DeviceId,
    profile::Harness,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::task::JoinSet;

const EVERY: Every = Every {
    open: Some(Duration::from_secs(60 * 60)),
    closed: Some(Duration::from_secs(6 * 60 * 60)),
};
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);
const JUST_NOW: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(30);
const NOT_KNOWN: &str = "couldn't find out which one is the newest";

#[derive(Clone)]
struct Looked {
    is: Version,
    elsewhere: BTreeMap<String, Version>,
    at_ms: u64,
    added: Option<Added>,
}

#[derive(Clone)]
struct Added {
    says: Installed,
    newer: BTreeMap<String, Download>,
}

impl Added {
    fn looked_up(says: Installed) -> Option<Looked> {
        let is = says.version.parse().ok()?;
        let newer = BTreeMap::new();
        Some(Self { says, newer }.is(is, 0))
    }

    fn is(self, is: Version, at_ms: u64) -> Looked {
        Looked {
            is,
            elsewhere: BTreeMap::new(),
            at_ms,
            added: Some(self),
        }
    }
}

impl Looked {
    fn is_said_by(&self, says: &Installed) -> bool {
        self.added.as_ref().is_some_and(|its| its.says == *says)
    }
}

pub struct NewestAgents {
    sources: Sources,
    known: BTreeMap<Harness, Looked>,
    trouble: BTreeMap<Harness, String>,
    most: BTreeMap<Harness, Version>,
}

type Versions = BTreeMap<String, String>;

impl From<Sources> for NewestAgents {
    fn from(sources: Sources) -> Self {
        Self {
            sources,
            known: BTreeMap::new(),
            trouble: BTreeMap::new(),
            most: BTreeMap::new(),
        }
    }
}

impl NewestAgents {
    fn of(&self, of: Harness) -> NewestAgent {
        let known = self.known.get(&of);
        let most = self.most.get(&of).copied();
        let is_added = known.is_some_and(|its| its.added.is_some());
        let offered = |is: Version| match on_offer(of, is, most, oldest(of)) {
            _ if is_added => is.to_string(),
            Ok(version) => version.to_string(),
            Err(_) => String::new(),
        };
        let version = known.map(|its| offered(its.is));
        let elsewhere = known.into_iter().flat_map(|its| &its.elsewhere);
        NewestAgent {
            version: version.unwrap_or_default(),
            elsewhere: elsewhere
                .map(|(system, is)| (system.clone(), offered(*is)))
                .collect(),
            as_of_ms: known.map(|known| known.at_ms).unwrap_or_default(),
            trouble: self.trouble.get(&of).cloned(),
        }
    }

    fn all(&self) -> BTreeMap<String, NewestAgent> {
        let all: BTreeSet<_> = self.known.keys().chain(self.trouble.keys()).collect();
        all.into_iter()
            .map(|of| (of.reported_as().to_owned(), self.of(*of)))
            .collect()
    }
}

fn versions(all: &BTreeMap<String, NewestAgent>, info: &WorkerInfo) -> Versions {
    let known = all.iter().filter(|(_, its)| !its.on(info).is_empty());
    known
        .map(|(name, its)| (name.clone(), its.on(info).to_owned()))
        .collect()
}

fn key(of: Harness) -> Key {
    Key::new(Kind::NewestAgents, of.slug())
}

fn used(view: &View) -> BTreeSet<Harness> {
    let index = view.index();
    let profiles = index.state.profiles.values();
    let has_a_profile: BTreeSet<_> = profiles.map(|profile| profile.harness).collect();
    let is_installed = |of: &Harness| {
        let mut workers = index.workers.values();
        workers.any(|info| info.agents.versions.contains_key(of.reported_as()))
    };
    let is_used = |of: &Harness| has_a_profile.contains(of) || is_installed(of);
    index.state.agents_on().filter(is_used).collect()
}

fn said_by_its_extension(state: &shared::State, of: Harness) -> Option<Installed> {
    let its = state.extensions.get(of.slug())?;
    its.agent_with_an_adapter()?.program
}

fn know_those_from_extensions(view: &mut View, used: &BTreeSet<Harness>) -> Vec<Harness> {
    let state = &view.index().state;
    let added = used.iter().filter(|of| has_an_adapter(**of));
    let says = added.filter_map(|of| Some((*of, said_by_its_extension(state, *of)?)));
    let says: BTreeMap<_, _> = says.collect();
    let NewestAgents { known, trouble, .. } = &mut view.mine_mut::<State>().agents;
    let before = (known.len(), trouble.len());
    known.retain(|of, its| {
        !has_an_adapter(*of) || says.get(of).is_some_and(|it| its.is_said_by(it))
    });
    trouble.retain(|of, _| !has_an_adapter(*of) || known.contains_key(of));
    let is_less = (known.len(), trouble.len()) != before;
    let mut said_anew = vec![];
    for (of, says) in says {
        if !known.contains_key(&of)
            && let Some(looked) = Added::looked_up(says)
        {
            known.insert(of, looked);
            said_anew.push(of);
        }
    }
    if is_less || !said_anew.is_empty() {
        show(view);
    }
    said_anew
}

fn is_followed(state: &shared::State, of: Harness) -> bool {
    if !has_an_adapter(of) {
        return true;
    }
    let says = said_by_its_extension(state, of);
    says.is_some_and(|says| says.published().is_some())
}

pub fn follow(view: &mut View) {
    let mut used = used(view);
    let said_anew = know_those_from_extensions(view, &used);
    let state = &view.index().state;
    used.retain(|of| is_followed(state, *of));
    let keys = used.iter().map(|of| key(*of)).collect();
    view.work(|work| {
        work.keep_only(Kind::NewestAgents, &keys);
        for of in used {
            let job = Job {
                key: key(of),
                every: EVERY,
                last_ms: None,
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, move |gateway, _| look(gateway, of));
        }
        for of in said_anew {
            work.again(&key(of));
        }
    });
}

enum Releases {
    AtGitHub(Vec<Value>),
    AtNpm(Lists),
}

impl Releases {
    async fn of(gateway: &Gateway, says: &Installed) -> std::result::Result<Option<Self>, String> {
        let (sources, github) = gateway.with(|core| {
            let view = core.view();
            let sources = view.mine::<State>().agents.sources.clone();
            (sources, view.github().clone())
        });
        Ok(match says.published() {
            Some(Published::AtGitHub(tag)) => {
                let all = github.releases(tag.repository).await;
                Some(Self::AtGitHub(all.map_err(|error| error.to_string())?))
            }
            Some(Published::AtNpm(packages)) => {
                let all = sources.npm.lists(&packages).await;
                Some(Self::AtNpm(all.map_err(|error| error.to_string())?))
            }
            None => None,
        })
    }

    fn newest(&self, says: Installed, rule: Rule) -> std::result::Result<Option<Looked>, String> {
        let newest = match (self, says.published()) {
            (Self::AtGitHub(all), Some(Published::AtGitHub(tag))) => {
                let newest = newest_at_github(&says, &tag, all, rule)?;
                newest.and_then(|its| Some((its.version.parse().ok()?, its.get)))
            }
            (Self::AtNpm(all), Some(Published::AtNpm(packages))) => {
                let newest = all.newest(&packages, &says.version, rule);
                newest.map(|is| (is, BTreeMap::new()))
            }
            _ => None,
        };
        let Some((is, newer)) = newest else {
            let said = Added::looked_up(says);
            return Ok(said.map(|its| Looked {
                at_ms: rule.now_ms,
                ..its
            }));
        };
        Ok(Some(Added { says, newer }.is(is, rule.now_ms)))
    }
}

fn to_follow(state: &shared::State, of: Harness) -> Option<Installed> {
    said_by_its_extension(state, of).filter(|_| is_followed(state, of))
}

async fn look_for_added(gateway: Gateway, of: Harness) -> Did {
    let says = gateway.with(|core| to_follow(&core.view().index().state, of));
    let Some(says) = says else {
        return Ok(Next::Usual);
    };
    let releases = Releases::of(&gateway, &says).await;
    gateway.with(|core| {
        let mut view = core.view();
        let is_asked_for = view.work(|work| work.is_asked_for(&key(of)));
        if to_follow(&view.index().state, of).as_ref() != Some(&says) {
            return Ok(Next::Usual);
        }
        let agents = &mut view.mine_mut::<State>().agents;
        let known = agents.known.get(&of);
        let rule = Rule {
            most: agents.most.get(&of).copied(),
            known: known.filter(|its| its.is_said_by(&says)).map(|its| its.is),
            is_asked_for,
            now_ms: now_ms(),
        };
        let looked = releases.and_then(|its| match its {
            Some(its) => its.newest(says, rule),
            None => Ok(None),
        });
        let did = match looked {
            Ok(looked) => {
                agents.known.extend(looked.map(|looked| (of, looked)));
                agents.trouble.remove(&of);
                Ok(Next::Usual)
            }
            Err(why) => {
                agents.trouble.insert(of, why.clone());
                Err(Failure::from(why).into())
            }
        };
        show(&mut view);
        did
    })
}

async fn look(gateway: Gateway, of: Harness) -> Did {
    if has_an_adapter(of) {
        return look_for_added(gateway, of).await;
    }
    let (sources, systems) = gateway.with(|core| {
        let view = core.view();
        let workers = view.index().workers.values();
        let systems = workers.filter_map(|info| info.system());
        let systems: BTreeSet<_> = systems.collect();
        (view.mine::<State>().agents.sources.clone(), systems)
    });
    let at_ms = now_ms();
    let elsewhere = match meh_link::pretend::newest_agent() {
        Some(_) => BTreeMap::new(),
        None => sources.elsewhere(of, systems).await,
    };
    let newest = match meh_link::pretend::newest_agent() {
        Some(pretend) => Ok(pretend),
        None => sources.newest(of).await.map_err(|error| error.to_string()),
    };
    gateway.with(|core| {
        let mut view = core.view();
        let agents = &mut view.mine_mut::<State>().agents;
        let looked = match newest {
            Ok(is) => {
                let before = agents.known.remove(&of);
                let mut all = before.map(|its| its.elsewhere).unwrap_or_default();
                all.extend(elsewhere);
                let looked = Looked {
                    is,
                    elsewhere: all,
                    at_ms,
                    added: None,
                };
                agents.known.insert(of, looked);
                agents.trouble.remove(&of);
                Ok(Next::Usual)
            }
            Err(why) => {
                agents.trouble.insert(of, why.clone());
                Err(Failure::from(why).into())
            }
        };
        show(&mut view);
        looked
    })
}

fn show(view: &mut View) {
    let newest_agents = view.mine::<State>().agents.all();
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

pub fn hold_back(view: &mut View, most: BTreeMap<Harness, Version>) {
    let agents = &mut view.mine_mut::<State>().agents;
    let mut to_look_for = vec![];
    for (of, its) in &mut agents.known {
        let Some(added) = &its.added else {
            continue;
        };
        if most.get(of).is_some_and(|most| its.is > *most)
            && let Some(said) = Added::looked_up(added.says.clone())
        {
            *its = said;
        }
        if most.get(of) != agents.most.get(of) {
            to_look_for.push(key(*of));
        }
    }
    agents.most = most;
    show(view);
    view.work(|work| to_look_for.iter().for_each(|key| work.again(key)));
}

pub fn tell(view: &mut View, worker: DeviceId) {
    let index = view.index();
    let info = index.workers.get(&worker).cloned().unwrap_or_default();
    let newest = versions(&index.newest_agents, &info);
    view.send(worker, order::NewestAgents { newest });
}

pub async fn check(gateway: &Gateway, of: Harness) -> NewestAgent {
    let asked = gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        if !is_followed(&view.index().state, of) {
            return None;
        }
        let known = view.mine::<State>().agents.known.get(&of);
        let oldest = now.saturating_sub(JUST_NOW.as_millis() as u64);
        let is_new = |its: &&Looked| its.at_ms > oldest && its.at_ms <= now;
        if known.filter(is_new).is_some_and(|its| its.added.is_none()) {
            return None;
        }
        let is_used = used(&view).contains(&of);
        let once = look(gateway.clone(), of);
        Some(view.work(|work| match is_used {
            true => work.now(&key(of), now),
            false => work.once(key(of), LONGEST_LOOK, async { once.await.map(drop) }, now),
        }))
    });
    if let Some(asked) = asked {
        let _ = asked.ends().await;
    }
    gateway.with(|core| core.view().mine::<State>().agents.of(of))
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

async fn find_added(
    gateway: &Gateway,
    asked: &AskForAgent,
) -> std::result::Result<AgentFile, String> {
    let of = asked.harness;
    let (says, looked, sources) = gateway.with(|core| {
        let view = core.view();
        let agents = &view.mine::<State>().agents;
        let says = said_by_its_extension(&view.index().state, of);
        let looked = agents.known.get(&of).cloned();
        (says, looked, agents.sources.clone())
    });
    let says = says.ok_or_else(|| NOT_KNOWN.to_owned())?;
    let system = &*asked.system;
    let lacks = || format!("{} has none for {system}", of.name());
    let looked = looked.filter(|its| its.is_said_by(&says));
    let newer = looked.filter(|its| its.is.to_string() != says.version);
    let as_a_file = |version: &str, its: &Download| AgentFile {
        version: version.to_owned(),
        url: its.url.clone(),
        sum: its.sha256.clone(),
        signature: None,
        program: its.file.clone(),
    };
    let said = says.get.get(system).ok_or_else(lacks)?;
    let Some(newer) = newer else {
        return Ok(as_a_file(&says.version, said));
    };
    let at_github = newer.added.as_ref().and_then(|its| its.newer.get(system));
    if let Some(its) = at_github {
        return Ok(as_a_file(&newer.is.to_string(), its));
    }
    let file = sources.file_at_npm(&says, newer.is, system).await;
    file.map_err(|error| error.to_string())
}

async fn find(gateway: &Gateway, asked: AskForAgent) -> std::result::Result<AgentFile, String> {
    let of = asked.harness;
    knows_system(&asked.system).map_err(|error| error.to_string())?;
    if has_an_adapter(of) {
        return find_added(gateway, &asked).await;
    }
    let checked = match takes_npms_latest(of) {
        true => Some(check(gateway, of).await),
        false => None,
    };
    let (sources, known, most) = gateway.with(|core| {
        let view = core.view();
        let agents = &view.mine::<State>().agents;
        let known = agents.known.get(&of).map(|known| known.is);
        (agents.sources.clone(), known, agents.most.get(&of).copied())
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

pub async fn update(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::{Elsewhere, bench::Adds, components::updates::hold_agents_back},
        install::tests::Npm,
        internet::Internet,
    };
    use meh_link::{
        api::{AgentVersion, AgentsThere, Order, Scope, What, WorkerCommand},
        build::Running,
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::system::System;
    use serde_json::json;
    use std::sync::Arc;
    use tokio::sync::mpsc;

    const CODEX: Harness = Harness::Codex;

    struct Bench {
        _folder: meh_testing::Folder,
        gateway: Gateway,
        npm: Arc<Npm>,
    }

    impl Bench {
        async fn new() -> Self {
            let npm = Npm::start().await;
            let folder = meh_testing::Folder::new();
            let gateway = Gateway::open_with(
                &folder,
                DeviceId::made_at(1),
                DeviceKey::generate(),
                "atlas",
                Elsewhere {
                    openai: String::new(),
                    github: npm.as_github(),
                    agents: npm.sources(),
                    internet: Internet::nowhere(),
                    apps: crate::gateway::Apps::default(),
                },
            );
            Self {
                _folder: folder,
                gateway: gateway.unwrap(),
                npm,
            }
        }

        async fn looks(&self) -> NewestAgent {
            self.looks_for(CODEX).await
        }

        async fn looks_for(&self, of: Harness) -> NewestAgent {
            let _ = look(self.gateway.clone(), of).await;
            self.gateway
                .with(|core| core.view().mine::<State>().agents.of(of))
        }

        fn pi_has(&self, releases: Value) {
            let mut lists = self.npm.lists.lock().unwrap();
            lists.insert("earendil-works/pi".to_owned(), releases);
        }

        fn pi_is_got(&self, change: impl FnOnce(&mut Value)) {
            self.gateway.with(|core| {
                let state = &mut core.index.index_mut().state;
                let pi = state.extensions.get_mut("pi").unwrap();
                let mut its: Value = serde_json::from_str(&pi.manifest).unwrap();
                change(&mut its["extensions"]["tools.meh"]["agent"]["program"]);
                pi.manifest = its.to_string().into();
                follow(&mut core.view());
            });
        }

        async fn pi_for(&self, system: &str) -> std::result::Result<AgentFile, String> {
            let asked = wants(Harness::added("pi").unwrap(), system, "0.0.0");
            find(&self.gateway, asked).await
        }

        fn used(&self) -> BTreeSet<Harness> {
            self.gateway.with(|core| used(&core.view()))
        }

        fn is_out(&self, version: Version) {
            *self.npm.newest.lock().unwrap() = version;
        }

        fn worker(&self, id: u64, has: &str) -> mpsc::Receiver<Order> {
            self.worker_with(CODEX, id, has)
        }

        fn worker_with(&self, of: Harness, id: u64, has: &str) -> mpsc::Receiver<Order> {
            let version = AgentVersion {
                version: has.to_owned(),
                ..AgentVersion::default()
            };
            let info = WorkerInfo {
                online: true,
                agents: AgentsThere {
                    versions: [(of.reported_as().to_owned(), version)].into(),
                    ..AgentsThere::default()
                },
                ..WorkerInfo::default()
            };
            let id = DeviceId::made_at(id);
            let device = Introduction {
                id,
                key: DeviceKey::generate().public(),
                name: format!("gpu-{id}"),
                kind: DeviceKind::Computer,
            };
            self.gateway.set(Adds::Device { device }).unwrap();
            self.gateway
                .core()
                .index
                .index_mut()
                .workers
                .insert(id, info);
            self.gateway.link(id).1
        }
    }

    fn told(orders: &mut mpsc::Receiver<Order>) -> Vec<String> {
        let mut told = vec![];
        while let Ok(order) = orders.try_recv() {
            if let What::NewestAgents(order::NewestAgents { newest }) = order.what {
                told.extend(newest.into_values());
            }
        }
        told
    }

    async fn is_asked(orders: &mut mpsc::Receiver<Order>) {
        while let Some(order) = orders.recv().await {
            if let What::Worker(order::Worker { command }) = order.what {
                assert!(matches!(command, WorkerCommand::UpdateAgent(_)));
                return;
            }
        }
        panic!("it went before it was asked");
    }

    #[tokio::test]
    async fn devices_hear_of_a_newer_agent_once_and_late_ones_when_they_come() {
        let bench = Bench::new().await;
        let mut early = bench.worker(2, "0.200.0");
        assert!(told(&mut early).is_empty());
        for version in [Version::new(0, 200, 0), Version::new(0, 201, 0)] {
            bench.is_out(version);
            for _ in 0..2 {
                bench.looks().await;
            }
        }
        assert_eq!(told(&mut early), ["0.200.0", "0.201.0"]);
        assert_eq!(told(&mut bench.worker(3, "0.200.0")), ["0.201.0"]);
    }

    #[tokio::test]
    async fn an_agent_that_only_a_device_has_is_looked_for_too() {
        let bench = Bench::new().await;
        assert!(bench.used().is_empty());
        let _orders = bench.worker(2, "0.200.0");
        assert_eq!(bench.used(), [CODEX].into());
    }

    #[tokio::test]
    async fn one_that_doesnt_work_with_meh_isnt_offered() {
        let bench = Bench::new().await;
        let (works, newest) = (Version::new(0, 200, 0), Version::new(0, 201, 0));
        bench.is_out(newest);
        hold_agents_back(&bench.gateway, [(CODEX, works)].into());
        let known = bench.looks().await;
        assert_eq!(known.version, "0.200.0");
        hold_agents_back(&bench.gateway, BTreeMap::new());
        let shown = &bench.gateway.index().newest_agents[CODEX.name()];
        assert_eq!(shown.version, "0.201.0");
    }

    fn wants(harness: Harness, system: &str, oldest: &str) -> AskForAgent {
        AskForAgent {
            harness,
            system: system.into(),
            oldest: oldest.into(),
        }
    }

    #[tokio::test]
    async fn a_device_gets_the_file_of_the_version_on_offer_before_anyone_has_a_profile() {
        let bench = Bench::new().await;
        assert!(bench.used().is_empty());
        tokio::spawn(bench.gateway.clone().works());
        let asks = async |oldest: &str| {
            let file = file(&bench.gateway, wants(CODEX, "darwin-arm64", oldest)).await;
            file.map(|file| file.version)
                .map_err(|error| error.to_string())
        };
        assert_eq!(asks("0.150.0").await.unwrap(), "0.200.0");
        hold_agents_back(&bench.gateway, [(CODEX, Version::new(0, 199, 0))].into());
        assert_eq!(asks("0.150.0").await.unwrap(), "0.199.0");
        let needs_newer = asks("0.200.0").await.unwrap();
        assert_eq!(needs_newer, "0.200.0", "the hold is for an older meh");
        let too_old = asks("0.201.0").await.unwrap_err();
        assert_eq!(too_old, "the newest one there is, 0.200.0, is too old");
        let odd = file(&bench.gateway, wants(CODEX, "../x", "0.150.0")).await;
        assert_eq!(odd.unwrap_err().to_string(), "meh has no agents for ../x");
    }

    #[tokio::test]
    async fn an_agent_from_an_extension_comes_from_where_it_says_and_only_that_version() {
        let bench = Bench::new().await;
        let pi = Harness::added("pi").unwrap();
        let state = bench.gateway.index().state;
        let its = state.extensions[pi.slug()].agent_with_an_adapter().unwrap();
        let asks = async |of: Harness, system: &str| {
            let file = file(&bench.gateway, wants(of, system, "0.0.0")).await;
            file.map_err(|error| error.to_string())
        };
        let found = asks(pi, "darwin-arm64").await.unwrap();
        let its = its.program.unwrap();
        let said = &its.get["darwin-arm64"];
        assert_eq!(
            (found.version, found.program),
            (its.version, said.file.clone())
        );
        assert_eq!(
            (found.url, found.sum),
            (said.url.clone(), said.sha256.clone())
        );
        let gone = asks(Harness::added("gone").unwrap(), "linux-x64").await;
        assert_eq!(gone.unwrap_err(), NOT_KNOWN);
        assert!(bench.npm.asked().is_empty());
    }

    const LONG_AGO: &str = "2025-01-01T00:00:00Z";
    const LINUX: &str = "linux-x64";

    fn at_version(program: &Value, version: &str) -> Value {
        let shipped = program["version"].as_str().unwrap();
        let its = program.to_string().replace(shipped, version);
        serde_json::from_str(&its).unwrap()
    }

    fn pi_release(version: &str, published: &str) -> Value {
        let manifest: Value = serde_json::from_str(meh_bundle::manifest("pi")).unwrap();
        let said = &manifest["extensions"]["tools.meh"]["agent"]["program"];
        let shipped = said["version"].as_str().unwrap();
        let all = said["get"].as_object().unwrap().values();
        let assets = all.map(|its| {
            let url = its["url"].as_str().unwrap().replace(shipped, version);
            json!({"browser_download_url": url, "digest": format!("sha256:{version}")})
        });
        json!({"draft": false, "prerelease": false, "published_at": published,
            "assets": assets.collect::<Vec<_>>()})
    }

    #[tokio::test]
    async fn one_from_an_extension_follows_githubs_releases() {
        let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
        let all = [
            ("1.98.0", LONG_AGO),
            ("1.99.0", LONG_AGO),
            ("1.99.1", "2999-01-01T00:00:00Z"),
        ];
        let all = all.map(|(version, published)| pi_release(version, published));
        bench.pi_has(json!(all));
        let _worker = bench.worker_with(pi, 2, "1.10.0");
        let mut shipped = String::new();
        bench.pi_is_got(|its| shipped = its["version"].as_str().unwrap().to_owned());
        assert_eq!(bench.pi_for(LINUX).await.unwrap().version, shipped);
        assert_eq!(bench.looks_for(pi).await.version, "1.99.0");
        let file = bench.pi_for(LINUX).await.unwrap();
        assert_eq!((&*file.version, &*file.sum), ("1.99.0", "1.99.0"));
        assert!(file.url.contains("/v1.99.0/"), "{}", file.url);

        let held = [(pi, Version::new(1, 98, 5))];
        hold_agents_back(&bench.gateway, held.into());
        assert_eq!(bench.pi_for(LINUX).await.unwrap().version, shipped);
        assert_eq!(bench.looks_for(pi).await.version, "1.98.0");
        assert_eq!(bench.pi_for(LINUX).await.unwrap().version, "1.98.0");
        hold_agents_back(&bench.gateway, BTreeMap::new());
        assert_eq!(bench.looks_for(pi).await.version, "1.99.0");

        bench.pi_is_got(|its| *its = at_version(its, "1.98.5"));
        let file = bench.pi_for(LINUX).await.unwrap();
        assert_eq!(file.version, "1.98.5", "a newer extension begins anew");
    }

    #[tokio::test]
    async fn asking_takes_the_newest_at_once_and_keeps_it() {
        let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
        let just_now = "2999-01-01T00:00:00Z";
        let mut a_try = pi_release("1.99.5", just_now);
        a_try["prerelease"] = json!(true);
        let all = [
            pi_release("1.98.0", LONG_AGO),
            pi_release("1.99.1", just_now),
            a_try,
        ];
        bench.pi_has(json!(all));
        let _worker = bench.worker_with(pi, 2, "1.10.0");
        bench.pi_is_got(|_| {});
        assert_eq!(bench.looks_for(pi).await.version, "1.98.0");

        let works = tokio::spawn(bench.gateway.clone().works());
        assert_eq!(check(&bench.gateway, pi).await.version, "1.99.1");
        assert_eq!(bench.looks_for(pi).await.version, "1.99.1", "it stays");
        hold_agents_back(&bench.gateway, [(pi, Version::new(1, 98, 5))].into());
        assert_eq!(check(&bench.gateway, pi).await.version, "1.98.0");
        hold_agents_back(&bench.gateway, BTreeMap::new());
        assert_eq!(bench.looks_for(pi).await.version, "1.98.0", "nobody asked");
        works.abort();
    }

    #[tokio::test]
    async fn a_newer_extension_is_looked_for_at_once_and_one_thats_gone_has_no_trouble() {
        let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
        let _worker = bench.worker_with(pi, 2, "1.10.0");
        bench.pi_is_got(|_| {});
        let works = tokio::spawn(bench.gateway.clone().works());
        let shown = || bench.gateway.index().newest_agents.get("pi").cloned();
        let has_trouble =
            |its: &Option<NewestAgent>| its.as_ref().is_some_and(|its| its.trouble.is_some());
        meh_testing::until(async || shown(), has_trouble).await;

        bench.pi_has(json!([pi_release("1.99.0", LONG_AGO)]));
        bench.pi_is_got(|its| *its = at_version(its, "1.98.5"));
        let is_newest = |its: &Option<NewestAgent>| {
            let its = its.as_ref();
            its.is_some_and(|its| its.version == "1.99.0" && its.trouble.is_none())
        };
        meh_testing::until(async || shown(), is_newest).await;

        works.abort();
        bench.npm.lists.lock().unwrap().clear();
        assert!(bench.looks_for(pi).await.trouble.is_some());
        bench.gateway.with(|core| {
            let state = &mut core.index.index_mut().state;
            state.extensions.remove("pi");
            follow(&mut core.view());
        });
        assert_eq!(shown(), None);
    }

    #[tokio::test]
    async fn one_from_an_extension_follows_its_package_on_npm() {
        let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
        let whole = json!({"name": "@acme/pi",
            "versions": {"1.10.0": {}, "1.11.0": {"deprecated": ""}, "1.11.5": {}, "1.12.0": {"deprecated": "it's broken"},
                "1.13.0-beta.1": {}, "1.14.0": {}, "2.0.0": {}},
            "time": {"unpublished": {"versions": []}, "1.10.0": LONG_AGO, "1.11.0": LONG_AGO, "1.11.5": LONG_AGO, "1.12.0": LONG_AGO,
                "1.13.0-beta.1": LONG_AGO, "1.14.0": "2999-01-01T00:00:00Z", "2.0.0": LONG_AGO}});
        let mut for_a_mac = whole.clone();
        for_a_mac["name"] = json!("@acme/pi-mac");
        for_a_mac["versions"]
            .as_object_mut()
            .unwrap()
            .remove("1.11.5");
        let lists = [("@acme/pi", whole), ("@acme/pi-mac", for_a_mac)];
        let lists = lists.map(|(name, list)| (name.to_owned(), list));
        bench.npm.lists.lock().unwrap().extend(lists);
        let _worker = bench.worker_with(pi, 2, "1.10.0");
        bench.pi_is_got(|its| {
            *its = json!({"version": "1.10.0", "get": {LINUX: {"sha256": "0".repeat(64),
                "url": "https://registry.npmjs.org/@acme/pi/-/pi-1.10.0.tgz",
                "file": "package/pi-1.10.0/pi"}, "darwin-arm64": {"sha256": "0".repeat(64),
                "url": "https://registry.npmjs.org/@acme/pi-mac/-/pi-mac-1.10.0.tgz",
                "file": "package/pi"}}});
        });
        let first = bench.pi_for(LINUX).await.unwrap();
        assert_eq!((&*first.version, first.signature), ("1.10.0", None));
        assert_eq!(
            bench.looks_for(pi).await.version,
            "1.11.0",
            "a Mac has no 1.11.5"
        );
        let file = bench.pi_for(LINUX).await.unwrap();
        assert_eq!(file.version, "1.11.0");
        assert_eq!(file.program.as_deref(), Some("package/pi-1.11.0/pi"));
        assert!(file.signature.is_some());
        let lacks = bench.pi_for("darwin-x64").await.unwrap_err();
        assert_eq!(lacks, "Pi has none for darwin-x64");
    }

    #[tokio::test]
    async fn antigravity_isnt_offered_while_its_held_back() {
        let of = Harness::Antigravity;
        let bench = Bench::new().await;
        let _ = look(bench.gateway.clone(), of).await;
        let shown = || {
            bench.gateway.index().newest_agents[of.name()]
                .version
                .clone()
        };
        assert_eq!(shown(), "1.5.99");
        let mut worker = bench.worker(2, "0.200.0");
        assert_eq!(told(&mut worker), ["1.5.99"]);
        let most = oldest(of);
        hold_agents_back(&bench.gateway, [(of, most)].into());
        assert_eq!(shown(), "", "Google only has its newest");
        let mut orders = std::iter::from_fn(|| worker.try_recv().ok());
        let takes_it_back =
            |order: Order| matches!(order.what, What::NewestAgents(its) if its.newest.is_empty());
        assert!(orders.any(takes_it_back));
        tokio::spawn(bench.gateway.clone().works());
        let asked = wants(of, "linux-x64", &most.to_string());
        let held = file(&bench.gateway, asked).await.unwrap_err();
        assert_eq!(held.to_string(), "the newest one doesn't work with meh yet");
    }

    #[tokio::test]
    async fn a_device_hears_what_is_newest_for_its_own_system() {
        let of = Harness::Antigravity;
        let bench = Bench::new().await;
        let other = match System::OF_THE_MEHD_HERE {
            System::LinuxArm64 => System::LinuxX64,
            _ => System::LinuxArm64,
        };
        *bench.npm.lags_on.lock().unwrap() = Some(other.name());
        let mut orders = bench.worker(2, "0.200.0");
        {
            let mut core = bench.gateway.core();
            let mut workers = core.index.index_mut().workers.values_mut();
            let its = |info: &&mut WorkerInfo| info.agents.versions.contains_key(CODEX.name());
            let info = workers.find(its).unwrap();
            info.update.build = Some(Running {
                file: other.mehd().to_owned(),
                ..Running::default()
            });
        }
        told(&mut orders);
        let _ = look(bench.gateway.clone(), of).await;
        assert_eq!(told(&mut orders), ["1.5.98"]);
        let index = bench.gateway.index();
        assert_eq!(index.newest_agents[of.name()].version, "1.5.99");
        let file = file(&bench.gateway, wants(of, other.name(), "1.0.0")).await;
        assert_eq!(file.unwrap().version, "1.5.98");
    }

    #[tokio::test]
    async fn what_was_known_stays_when_npm_is_away_and_it_says_so() {
        let bench = Bench::new().await;
        let before = bench.looks().await;
        assert!(before.trouble.is_none() && before.as_of_ms > 0);
        *bench.npm.forged.lock().unwrap() = true;
        let after = bench.looks().await;
        assert_eq!(
            (&after.version, after.as_of_ms),
            (&before.version, before.as_of_ms)
        );
        assert!(after.trouble.unwrap().contains("isn't signed"));
    }

    #[tokio::test]
    async fn only_devices_that_are_behind_are_asked_to_update() {
        let bench = Bench::new().await;
        bench.is_out(Version::new(0, 201, 0));
        let (mut old, _new) = (bench.worker(2, "0.200.0"), bench.worker(3, "0.201.0"));
        let _unknown = bench.worker(4, "nightly");
        let gateway = bench.gateway.clone();
        bench.looks().await;
        let behind = gateway.with(|core| behind_with(&core.view(), CODEX));
        assert_eq!(behind.len(), 1);
        let index = gateway.index();
        for id in index.workers.keys() {
            let shown = index
                .device(*id)
                .agent(CODEX)
                .is_some_and(|its| its.can_update);
            assert_eq!(shown, behind.contains(id), "the apps offer what it does");
        }
        let updating = tokio::spawn({
            let gateway = gateway.clone();
            async move {
                let own = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
                update(&gateway, &own, CODEX, None).await
            }
        });
        is_asked(&mut old).await;
        drop(old);
        gateway.core().end_link(behind[0]);
        assert!(updating.await.unwrap().contains_key(&behind[0]));
    }
}
