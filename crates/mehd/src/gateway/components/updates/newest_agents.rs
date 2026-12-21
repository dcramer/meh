use super::State;
use crate::{
    gateway::{
        Gateway, Result, View,
        base::work::{Did, Every, Job, Next},
        shared::{access::Caller, api::asks},
    },
    install::{Sources, knows_system, oldest, on_offer},
    now_ms,
};
use meh_link::{
    answer::Failure,
    api::{
        NewestAgent, News,
        agents::{AgentFile, AskForAgent},
        for_worker, order,
        work::{Key, Kind},
    },
    release::Version,
};
use meh_proto::{id::DeviceId, profile::Harness};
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

#[derive(Clone, Copy)]
struct Looked {
    is: Version,
    at_ms: u64,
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
        let version = known.and_then(|its| on_offer(of, its.is, most, oldest(of)).ok());
        let version = version.map(|version| version.to_string());
        NewestAgent {
            version: version.unwrap_or_default(),
            as_of_ms: known.map(|known| known.at_ms).unwrap_or_default(),
            trouble: self.trouble.get(&of).cloned(),
        }
    }

    fn all(&self) -> BTreeMap<String, NewestAgent> {
        let looked = |of: &Harness| self.known.contains_key(of) || self.trouble.contains_key(of);
        let looked = Harness::ALL.into_iter().filter(looked);
        looked
            .map(|of| (of.name().to_owned(), self.of(of)))
            .collect()
    }
}

fn versions(all: &BTreeMap<String, NewestAgent>) -> Versions {
    let known = all.iter().filter(|(_, its)| !its.version.is_empty());
    known
        .map(|(name, its)| (name.clone(), its.version.clone()))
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
        workers.any(|info| info.agents.versions.contains_key(of.name()))
    };
    let is_used = |of: &Harness| has_a_profile.contains(of) || is_installed(of);
    Harness::ALL.into_iter().filter(is_used).collect()
}

pub fn follow(view: &mut View) {
    let used = used(view);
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
    });
}

async fn look(gateway: Gateway, of: Harness) -> Did {
    let sources = gateway.with(|core| core.view().mine::<State>().agents.sources.clone());
    let at_ms = now_ms();
    let newest = match meh_link::pretend::newest_agent() {
        Some(pretend) => Ok(pretend),
        None => sources.newest(of).await.map_err(|error| error.to_string()),
    };
    gateway.with(|core| {
        let mut view = core.view();
        let agents = &mut view.mine_mut::<State>().agents;
        let looked = match newest {
            Ok(is) => {
                agents.known.insert(of, Looked { is, at_ms });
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
    let before = &view.index().newest_agents;
    if *before == newest_agents {
        return;
    }
    let is_news = versions(before) != versions(&newest_agents);
    view.show(News::NewestAgents { newest_agents });
    if is_news {
        for worker in view.linked() {
            tell(view, worker);
        }
    }
}

pub fn hold_back(view: &mut View, most: BTreeMap<Harness, Version>) {
    view.mine_mut::<State>().agents.most = most;
    show(view);
}

pub fn tell(view: &mut View, worker: DeviceId) {
    let newest = versions(&view.index().newest_agents);
    view.send(worker, order::NewestAgents { newest });
}

pub async fn check(gateway: &Gateway, of: Harness) -> NewestAgent {
    let asked = gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        let known = view.mine::<State>().agents.known.get(&of);
        let oldest = now.saturating_sub(JUST_NOW.as_millis() as u64);
        if known.is_some_and(|known| known.at_ms > oldest && known.at_ms <= now) {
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
        looks.spawn(async move { (of.name().to_owned(), check(&gateway, of).await) });
    }
    looks.join_all().await.into_iter().collect()
}

async fn find(gateway: &Gateway, asked: AskForAgent) -> std::result::Result<AgentFile, String> {
    let of = asked.harness;
    knows_system(&asked.system).map_err(|error| error.to_string())?;
    let its = check(gateway, of).await;
    let (sources, known, most) = gateway.with(|core| {
        let view = core.view();
        let agents = &view.mine::<State>().agents;
        let known = agents.known.get(&of).map(|known| known.is);
        (agents.sources.clone(), known, agents.most.get(&of).copied())
    });
    let newest = known.ok_or_else(|| its.trouble.unwrap_or_else(|| NOT_KNOWN.to_owned()))?;
    let file = sources.file(&asked, newest, most).await;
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
        gateway::{
            Elsewhere, bench::Adds, components::updates::hold_agents_back, shared::github::Places,
        },
        install::tests::Npm,
        internet::Internet,
    };
    use meh_link::{
        api::{AgentVersion, AgentsThere, Order, Scope, What, WorkerCommand, WorkerInfo},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use std::sync::Arc;
    use tokio::sync::mpsc::UnboundedReceiver;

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
                    github: Places::usual(),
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
            let _ = look(self.gateway.clone(), CODEX).await;
            self.gateway
                .with(|core| core.view().mine::<State>().agents.of(CODEX))
        }

        fn used(&self) -> BTreeSet<Harness> {
            self.gateway.with(|core| used(&core.view()))
        }

        fn is_out(&self, version: Version) {
            *self.npm.newest.lock().unwrap() = version;
        }

        fn worker(&self, id: u64, has: &str) -> UnboundedReceiver<Order> {
            let version = AgentVersion {
                version: has.to_owned(),
                ..AgentVersion::default()
            };
            let info = WorkerInfo {
                online: true,
                agents: AgentsThere {
                    versions: [(CODEX.name().to_owned(), version)].into(),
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

    fn told(orders: &mut UnboundedReceiver<Order>) -> Vec<String> {
        let mut told = vec![];
        while let Ok(order) = orders.try_recv() {
            if let What::NewestAgents(order::NewestAgents { newest }) = order.what {
                told.extend(newest.into_values());
            }
        }
        told
    }

    async fn is_asked(orders: &mut UnboundedReceiver<Order>) {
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
        gateway.end_link(&mut gateway.core(), behind[0]);
        assert!(updating.await.unwrap().contains_key(&behind[0]));
    }
}
