pub mod leftover;

use super::{
    Core, Gateway, Result as Answer,
    kept::{Kept, Result, Source, Trouble},
};
use crate::{install::Sources, now_ms};
use meh_link::{
    api::{NewestAgent, NewestAgents, News, Scope, for_worker, order},
    release::Version,
};
use meh_proto::{id::DeviceId, profile::Harness};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub type Newest = Kept<Makers>;

const GLANCE: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(60 * 60);
const AFTER_TROUBLE: Duration = Duration::from_secs(10 * 60);
const JUST_NOW: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(30);

pub struct Makers(Sources);

impl Makers {
    pub fn at(sources: Sources) -> Newest {
        Kept::new(Self(sources), BTreeMap::new(), |_, _| {})
    }

    async fn newest(&self, of: Harness) -> Result<Version> {
        if let Some(pretend) = meh_link::pretend::newest_agent() {
            return Ok(pretend);
        }
        let newest = self.0.newest(of).await;
        newest.map_err(|error| Trouble::Refused(error.to_string()))
    }
}

impl Source for Makers {
    type Key = Harness;
    type Value = Version;

    async fn peek(&self, keys: &[Harness]) -> Result<BTreeMap<Harness, Result<String>>> {
        let mut marks = BTreeMap::new();
        for of in keys {
            let newest = self.newest(*of).await;
            marks.insert(*of, newest.map(|version| version.to_string()));
        }
        Ok(marks)
    }

    async fn read(&self, keys: &[Harness]) -> Result<BTreeMap<Harness, Result<Version>>> {
        let mut read = BTreeMap::new();
        for of in keys {
            read.insert(*of, self.newest(*of).await);
        }
        Ok(read)
    }
}

impl Gateway {
    pub async fn watch_agents(self) {
        let mut next_ms = BTreeMap::new();
        loop {
            let used = self.used_agents();
            next_ms.retain(|of, _| used.contains(of));
            let now = now_ms();
            let is_due = |of: &Harness| next_ms.get(of).is_none_or(|next| *next <= now);
            let due: Vec<_> = used.into_iter().filter(is_due).collect();
            for of in due {
                let wait = match self.look_for_agent(of, Duration::ZERO).await.trouble {
                    None => EVERY,
                    Some(_) => AFTER_TROUBLE,
                };
                next_ms.insert(of, now + wait.as_millis() as u64);
            }
            let _ = tokio::time::timeout(GLANCE, self.0.agents_wanted.notified()).await;
        }
    }

    fn used_agents(&self) -> BTreeSet<Harness> {
        let core = self.core();
        let profiles = core.index.state.profiles.values();
        let has_a_profile: BTreeSet<_> = profiles.map(|profile| profile.harness).collect();
        let is_installed = |of: &Harness| {
            let mut workers = core.index.workers.values();
            workers.any(|info| info.agents.versions.contains_key(of.name()))
        };
        let is_used = |of: &Harness| has_a_profile.contains(of) || is_installed(of);
        Harness::ALL.into_iter().filter(is_used).collect()
    }

    async fn look_for_agent(&self, of: Harness, at_most: Duration) -> NewestAgent {
        let known = self.0.newest_agents.get(&of, at_most).await;
        let mut core = self.core();
        let newest = match known {
            Ok(known) => NewestAgent {
                version: core.held_back(of, known.is).to_string(),
                as_of_ms: known.as_of_ms,
                trouble: known.trouble,
            },
            Err(trouble) => NewestAgent {
                trouble: Some(trouble.to_string()),
                ..NewestAgent::default()
            },
        };
        let mut all = core.index.newest_agents.clone();
        all.insert(of.name().to_owned(), newest.clone());
        self.show_newest_agents(&mut core, all);
        newest
    }

    pub fn hold_agents_back(&self, most: BTreeMap<Harness, Version>) {
        let mut core = self.core();
        core.most_agents = most;
        let mut all = core.index.newest_agents.clone();
        for of in Harness::ALL {
            let known = self.0.newest_agents.known(&of);
            if let Some((its, known)) = all.get_mut(of.name()).zip(known) {
                its.version = core.held_back(of, known.is).to_string();
            }
        }
        self.show_newest_agents(&mut core, all);
    }

    fn show_newest_agents(&self, core: &mut Core, newest_agents: NewestAgents) {
        let before = core.index.newest_agents.clone();
        if before != newest_agents {
            let newest_agents = newest_agents.clone();
            core.index.show(News::NewestAgents { newest_agents });
        }
        if versions(&before) != versions(&newest_agents) {
            for worker in core.links.keys().copied().collect::<Vec<_>>() {
                core.tell_newest_agents(worker);
            }
        }
    }

    pub async fn check_agent(&self, device: DeviceId, of: Harness) -> Answer<NewestAgent> {
        self.core().may(device, Scope::Admin)?;
        Ok(self.look_for_agent(of, JUST_NOW).await)
    }

    pub async fn update_agent(
        &self,
        device: DeviceId,
        of: Harness,
    ) -> Answer<BTreeMap<DeviceId, String>> {
        self.core().may(device, Scope::Admin)?;
        self.look_for_agent(of, JUST_NOW).await;
        Ok(self.update_where_its_behind(device, of).await)
    }

    async fn update_where_its_behind(
        &self,
        device: DeviceId,
        of: Harness,
    ) -> BTreeMap<DeviceId, String> {
        let behind = self.core().behind_with(of);
        let mut problems = BTreeMap::new();
        for worker in behind {
            let update = for_worker::UpdateAgent { harness: of }.into();
            let asked = self.command_worker(device, worker, update);
            let slow = |_| super::GatewayError::TooSlow(self.core().device_name(worker));
            let asked = tokio::time::timeout(PATIENCE, asked).await.map_err(slow);
            if let Err(problem) = asked.flatten() {
                problems.insert(worker, problem.to_string());
            }
        }
        problems
    }
}

fn versions(all: &NewestAgents) -> BTreeMap<String, String> {
    let known = all.iter().filter(|(_, its)| !its.version.is_empty());
    known
        .map(|(name, its)| (name.clone(), its.version.clone()))
        .collect()
}

impl Core {
    fn held_back(&self, of: Harness, newest: Version) -> Version {
        let most = self.most_agents.get(&of).copied();
        most.map_or(newest, |most| newest.min(most))
    }

    fn behind_with(&self, of: Harness) -> Vec<DeviceId> {
        let newest = self.index.newest_agents.get(of.name());
        let newest = newest.and_then(|its| its.version.parse::<Version>().ok());
        let workers = self.index.workers.iter().filter(|(_, info)| info.online);
        let behind = workers.filter(|(_, info)| {
            let has = info
                .agents
                .versions
                .get(of.name())
                .filter(|its| !its.is_given);
            let has = has.and_then(|its| its.version.parse::<Version>().ok());
            has.zip(newest).is_some_and(|(has, newest)| has < newest)
        });
        behind.map(|(id, _)| *id).collect()
    }

    pub(super) fn tell_newest_agents(&mut self, worker: DeviceId) {
        let newest = versions(&self.index.newest_agents);
        if !newest.is_empty() {
            let _ = self.send(worker, None, order::NewestAgents { newest });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::{Elsewhere, changes::Op, github::Places, icons::Web},
        install::tests::Npm,
    };
    use meh_link::{
        api::{AgentVersion, AgentsThere, WorkerCommand, WorkerInfo, order::Order, order::What},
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
                    icons: Web::nowhere(),
                },
            );
            Self {
                _folder: folder,
                gateway: gateway.unwrap(),
                npm,
            }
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
            self.gateway.set(Op::Device { device }).unwrap();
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
                bench.gateway.look_for_agent(CODEX, Duration::ZERO).await;
            }
        }
        assert_eq!(told(&mut early), ["0.200.0", "0.201.0"]);
        assert_eq!(told(&mut bench.worker(3, "0.200.0")), ["0.201.0"]);
    }

    #[tokio::test]
    async fn an_agent_that_only_a_device_has_is_looked_for_too() {
        let bench = Bench::new().await;
        assert!(bench.gateway.used_agents().is_empty());
        let _orders = bench.worker(2, "0.200.0");
        assert_eq!(bench.gateway.used_agents(), [CODEX].into());
    }

    #[tokio::test]
    async fn one_that_doesnt_work_with_meh_isnt_offered() {
        let bench = Bench::new().await;
        let (works, newest) = (Version::new(0, 200, 0), Version::new(0, 201, 0));
        bench.is_out(newest);
        bench.gateway.hold_agents_back([(CODEX, works)].into());
        let known = bench.gateway.look_for_agent(CODEX, Duration::ZERO).await;
        assert_eq!(known.version, "0.200.0");
        bench.gateway.hold_agents_back(BTreeMap::new());
        let shown = &bench.gateway.index().newest_agents[CODEX.name()];
        assert_eq!(shown.version, "0.201.0");
    }

    #[tokio::test]
    async fn what_was_known_stays_when_npm_is_away_and_it_says_so() {
        let bench = Bench::new().await;
        let look = || bench.gateway.look_for_agent(CODEX, Duration::ZERO);
        let before = look().await;
        assert!(before.trouble.is_none() && before.as_of_ms > 0);
        *bench.npm.forged.lock().unwrap() = true;
        let after = look().await;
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
        let (gateway, own) = (bench.gateway.clone(), bench.gateway.id());
        gateway.look_for_agent(CODEX, Duration::ZERO).await;
        let behind = gateway.core().behind_with(CODEX);
        assert_eq!(behind.len(), 1);
        let by_a_worker = gateway.update_agent(behind[0], CODEX).await;
        assert!(by_a_worker.is_err(), "no client");
        let updating = tokio::spawn({
            let gateway = gateway.clone();
            async move { gateway.update_where_its_behind(own, CODEX).await }
        });
        is_asked(&mut old).await;
        drop(old);
        gateway.end_link(&mut gateway.core(), behind[0]);
        assert!(updating.await.unwrap().contains_key(&behind[0]));
    }
}
