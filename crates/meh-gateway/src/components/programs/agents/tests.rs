use super::{
    super::{Most, follow, hold_back},
    *,
};
use crate::{Elsewhere, Keep, While, github::Places, test_harness::joins};
use meh_daemon_common::{agent_releases::tests::Npm, internet::Internet};
use meh_link::{
    api::{
        AgentVersion, AgentsThere, GatewayEnvelope, GatewayRequest, Scope, WorkerCommand,
        mcp::Links, settings::Change,
    },
    build::Running,
    keys::DeviceKey,
    pairing::DeviceKind,
};
use meh_proto::system::System;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;

const CODEX: Harness = Harness::Codex;
const PI: &str = "@earendil-works/pi-coding-agent";

fn hold_agents_back(gateway: &Gateway, agents: BTreeMap<Harness, Version>) {
    let most = Most {
        agents,
        ..Most::default()
    };
    hold_back(gateway, most);
}

fn looks_at(gateway: &Gateway, of: Harness) -> Followed {
    gateway.with(|core| followed(&core.view().index().state, of).unwrap())
}

struct Bench {
    _folder: meh_testing::TestDir,
    gateway: Gateway,
    npm: Arc<Npm>,
}

impl Bench {
    async fn new() -> Self {
        let (folder, npm) = (meh_testing::TestDir::new(), Npm::start().await);
        Self {
            gateway: Self::opens(&folder, &npm),
            _folder: folder,
            npm,
        }
    }

    fn opens(folder: &meh_testing::TestDir, npm: &Npm) -> Gateway {
        let gateway = Gateway::open_with(
            folder,
            DeviceId::made_at(1),
            DeviceKey::generate(),
            "atlas",
            Elsewhere {
                openai: String::new(),
                github: Places {
                    site: npm.url().to_owned(),
                    api: npm.url().to_owned(),
                },
                agents: npm.sources(),
                internet: Internet::nowhere(),
                apps: crate::Apps::default(),
            },
        );
        gateway.unwrap()
    }

    fn starts_again(self) -> Self {
        let Self {
            _folder: folder,
            gateway,
            npm,
        } = self;
        drop(gateway);
        Self {
            gateway: Self::opens(&folder, &npm),
            _folder: folder,
            npm,
        }
    }

    async fn looks(&self) -> NewestAgent {
        self.looks_for(CODEX).await
    }

    async fn looks_for(&self, of: Harness) -> NewestAgent {
        let _ = look(self.gateway.clone(), looks_at(&self.gateway, of)).await;
        self.gateway.with(|core| is_there_now(&core.view(), of))
    }

    fn pi_has(&self, versions: &[(&str, &str)]) {
        let of = |its: Value| {
            versions
                .iter()
                .map(move |(version, _)| (*version, its.clone()))
        };
        let versions_there: BTreeMap<_, _> = of(json!({})).collect();
        let time: BTreeMap<_, _> = versions.iter().copied().collect();
        let list = json!({"name": PI, "versions": versions_there, "time": time});
        self.npm.lists.lock().unwrap().insert(PI.to_owned(), list);
    }

    fn edits(&self, change: impl FnOnce(&mut shared::State)) {
        let saved = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    change(state);
                    Ok(())
                })
            })
        });
        saved.unwrap();
        self.gateway.with(|core| follow(&mut core.view()));
    }

    fn pi_is_got(&self, change: impl FnOnce(&mut Value)) {
        self.edits(|state| {
            let pi = state.extensions.get_mut("pi").unwrap();
            let mut its: Value = serde_json::from_str(&pi.manifest).unwrap();
            change(&mut its["extensions"]["tools.meh"]["agent"]["program"]);
            pi.manifest = its.to_string().into();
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

    fn worker(&self, id: u64, has: &str) -> mpsc::Receiver<GatewayEnvelope> {
        self.worker_with(CODEX, id, has)
    }

    fn worker_with(&self, of: Harness, id: u64, has: &str) -> mpsc::Receiver<GatewayEnvelope> {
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
        let id = joins(
            &self.gateway,
            id,
            &format!("gpu-{id}"),
            DeviceKind::Computer,
        );
        self.gateway
            .core()
            .index
            .index_mut()
            .workers
            .insert(id, info);
        self.gateway.link(id).1
    }
}

fn told(orders: &mut mpsc::Receiver<GatewayEnvelope>) -> Vec<String> {
    let mut told = vec![];
    while let Ok(order) = orders.try_recv() {
        if let GatewayRequest::NewestAgents(gateway_rpc::NewestAgents { newest }) = order.what {
            told.extend(newest.into_values());
        }
    }
    told
}

async fn is_asked(orders: &mut mpsc::Receiver<GatewayEnvelope>) {
    while let Some(order) = orders.recv().await {
        if let GatewayRequest::Worker(gateway_rpc::Worker { command }) = order.what {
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
    assert_eq!(found.version, its.since);
    assert!(found.signature.is_some(), "npm signed it");
    let gone = asks(Harness::added("gone").unwrap(), "linux-x64").await;
    assert_eq!(gone.unwrap_err(), NOT_KNOWN);
    let looked = "@earendil-works/pi-coding-agent".to_owned();
    assert_eq!(bench.npm.asked(), [looked, its.since], "and nothing else");
}

#[tokio::test]
async fn one_someone_asked_for_is_looked_for_before_anyone_has_it() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    assert!(!bench.used().contains(&pi));
    let extension = pi.slug().to_owned();
    bench.gateway.set(Change::WantAgent { extension }).unwrap();
    assert!(bench.used().contains(&pi));
}

#[tokio::test]
async fn a_first_file_waits_a_little_for_the_look_that_runs_and_asks_npm_nothing_itself() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    let held = bench.npm.holds.lock().await;
    let extension = pi.slug().to_owned();
    bench.gateway.set(Change::WantAgent { extension }).unwrap();
    let works = tokio::spawn(bench.gateway.clone().works());
    let asked = || {
        let asked = bench.npm.asked().into_iter();
        asked.filter(|its| its == PI).count()
    };
    meh_testing::until(async || asked(), |count| *count == 1).await;
    tokio::time::pause();
    tokio::join!(
        first_look(&bench.gateway, looks_at(&bench.gateway, pi)),
        first_look(&bench.gateway, looks_at(&bench.gateway, pi))
    );
    assert_eq!(asked(), 1, "both waited for the one that runs");
    drop(held);
    works.abort();
}

const LONG_AGO: &str = "2025-01-01T00:00:00Z";
const NOT_YET: &str = "2999-01-01T00:00:00Z";
const LINUX: &str = "linux-x64";

#[tokio::test]
async fn one_from_an_extension_takes_what_isnt_held_back() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    let _worker = bench.worker_with(pi, 2, "1.10.0");
    let mut shipped = String::new();
    bench.pi_is_got(|its| shipped = its["since"].as_str().unwrap().to_owned());
    let gets = async || bench.pi_for(LINUX).await.unwrap().version;
    assert_eq!(gets().await, shipped, "npm lists none");
    bench.pi_has(&[
        ("1.98.0", LONG_AGO),
        ("1.99.0", LONG_AGO),
        ("1.99.1", NOT_YET),
    ]);
    assert_eq!(gets().await, "1.99.0", "it waits for the first look");

    let held = [(pi, Version::new(1, 98, 5))];
    hold_agents_back(&bench.gateway, held.into());
    assert_eq!(gets().await, "1.98.0");
    hold_agents_back(&bench.gateway, BTreeMap::new());
    assert_eq!(bench.looks_for(pi).await.version, "1.99.0");

    bench.pi_is_got(|its| its["since"] = json!("1.98.5"));
    bench.npm.lists.lock().unwrap().clear();
    assert_eq!(gets().await, "1.98.5", "a newer extension begins anew");
}

#[tokio::test]
async fn a_device_that_cant_install_from_npm_yet_only_hears_of_the_others() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    bench.pi_has(&[("1.99.0", LONG_AGO)]);
    let _worker = bench.worker_with(pi, 2, "1.10.0");
    bench.pi_is_got(|_| {});
    assert_eq!(bench.looks_for(pi).await.version, "1.99.0");
    let device = *bench.gateway.index().workers.keys().next().unwrap();
    let hears = |knows_extensions: u32| {
        let as_one_that = Links {
            knows_extensions,
            ..Links::OURS
        };
        let (_, mut orders) = bench.gateway.links_as(device, as_one_that);
        told(&mut orders)
    };
    assert!(hears(SINCE_NPM - 1).iter().all(|its| its != "1.99.0"));
    assert!(hears(SINCE_NPM).contains(&"1.99.0".to_owned()));
}

#[tokio::test]
async fn asking_takes_the_newest_at_once_and_keeps_it() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    bench.pi_has(&[
        ("1.98.0", LONG_AGO),
        ("1.99.1", NOT_YET),
        ("1.99.5-beta.1", NOT_YET),
    ]);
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
async fn what_was_found_is_still_known_after_a_restart() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    bench.pi_has(&[("1.99.1", LONG_AGO)]);
    let before = [bench.looks().await, bench.looks_for(pi).await];
    assert_eq!(before[1].version, "1.99.1");
    let bench = bench.starts_again();
    let now = |of| bench.gateway.with(|core| is_there_now(&core.view(), of));
    assert_eq!([now(CODEX), now(pi)], before);
    hold_agents_back(&bench.gateway, [(pi, Version::new(1, 98, 0))].into());
    assert_ne!(now(pi).version, "1.99.1");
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

    bench.pi_has(&[("1.99.0", LONG_AGO)]);
    bench.pi_is_got(|its| its["since"] = json!("1.98.5"));
    let is_newest = |its: &Option<NewestAgent>| {
        let its = its.as_ref();
        its.is_some_and(|its| its.version == "1.99.0" && its.trouble.is_none())
    };
    meh_testing::until(async || shown(), is_newest).await;

    works.abort();
    bench.npm.lists.lock().unwrap().clear();
    assert!(bench.looks_for(pi).await.trouble.is_some());
    bench.edits(|state| drop(state.extensions.remove("pi")));
    assert_eq!(shown(), None);
}

#[tokio::test]
async fn one_from_an_extension_follows_its_package_on_npm() {
    let (bench, pi) = (Bench::new().await, Harness::added("pi").unwrap());
    let whole = json!({"name": "@acme/pi-linux-x64",
        "versions": {"1.10.0": {}, "1.11.0": {"deprecated": ""}, "1.11.5": {}, "1.12.0": {"deprecated": "it's broken"}, "1.12.5": {"engines": {"node": ">=99"}},
            "1.13.0-beta.1": {}, "1.14.0": {}, "2.0.0": {}},
        "time": {"unpublished": {"versions": []}, "1.10.0": LONG_AGO, "1.11.0": LONG_AGO, "1.11.5": LONG_AGO, "1.12.0": LONG_AGO, "1.12.5": LONG_AGO,
            "1.13.0-beta.1": LONG_AGO, "1.14.0": "2999-01-01T00:00:00Z", "2.0.0": LONG_AGO}});
    let mut for_a_mac = whole.clone();
    for_a_mac["name"] = json!("@acme/pi-darwin-arm64");
    for_a_mac["versions"]
        .as_object_mut()
        .unwrap()
        .remove("1.11.5");
    let lists = [
        ("@acme/pi-linux-x64", whole),
        ("@acme/pi-darwin-arm64", for_a_mac),
    ];
    let lists = lists.map(|(name, list)| (name.to_owned(), list));
    bench.npm.lists.lock().unwrap().extend(lists);
    let _worker = bench.worker_with(pi, 2, "1.10.0");
    bench.pi_is_got(|its| {
        *its = json!({"npm": "@acme/pi-${SYSTEM}", "since": "1.10.0",
            "file": {LINUX: "pi", "darwin-arm64": "pi"}});
    });
    let file = bench.pi_for(LINUX).await.unwrap();
    assert_eq!(file.version, "1.11.0", "a Mac has no 1.11.5");
    assert!(file.signature.is_some());
    let lacks = bench.pi_for("darwin-x64").await.unwrap_err();
    assert_eq!(lacks, "Pi has none for darwin-x64");
}

#[tokio::test]
async fn antigravity_isnt_offered_while_its_held_back() {
    let of = Harness::Antigravity;
    let bench = Bench::new().await;
    let _ = look(bench.gateway.clone(), looks_at(&bench.gateway, of)).await;
    let shown = || {
        bench.gateway.index().newest_agents[of.name()]
            .version
            .clone()
    };
    assert_eq!(shown(), "1.5.99");
    let mut worker = bench.worker(2, "0.200.0");
    assert_eq!(told(&mut worker), ["1.5.99"]);
    let most = oldest_supported(of);
    hold_agents_back(&bench.gateway, [(of, most)].into());
    assert_eq!(shown(), "", "Google only has its newest");
    let mut orders = std::iter::from_fn(|| worker.try_recv().ok());
    let takes_it_back = |order: GatewayEnvelope| matches!(order.what, GatewayRequest::NewestAgents(its) if its.newest.is_empty());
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
    let _ = look(bench.gateway.clone(), looks_at(&bench.gateway, of)).await;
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

#[tokio::test]
async fn whats_shown_is_what_somebody_looked_for_and_is_on() {
    let bench = Bench::new().await;
    let pi = Harness::added("pi").unwrap();
    bench.pi_has(&[("1.900.0", "2026-12-10T00:00:00Z")]);
    let works = tokio::spawn(bench.gateway.clone().works());
    let shows = |of: Harness| {
        let all = bench.gateway.index().newest_agents;
        all.get(of.reported_as()).map(|its| its.version.clone())
    };
    assert!(!bench.used().contains(&pi));
    assert_eq!(shows(pi), None);
    for of in [pi, CODEX] {
        let found = check(&bench.gateway, of).await;
        assert_eq!((found.trouble, shows(of)), (None, Some(found.version)));
        let turns = |is_on: bool| {
            bench.edits(|state| match is_on {
                true => state.extensions_off.retain(|its| its != of.slug()),
                false => state.extensions_off.extend([of.slug().to_owned()]),
            });
        };
        turns(false);
        assert_eq!(shows(of), None, "{of} is off");
        turns(true);
        assert!(shows(of).is_some());
    }

    works.abort();
    let before = looks_at(&bench.gateway, pi).mark;
    bench.pi_is_got(|its| its["since"] = json!("1.800.0"));
    let fails = |mark: &str| {
        let why = Some("npm is away".to_owned());
        bench
            .gateway
            .with(|core| looked(&mut core.view(), pi, mark, why));
        let shown = bench.gateway.index().newest_agents;
        shown
            .get(pi.reported_as())
            .and_then(|its| its.trouble.clone())
    };
    assert_eq!(fails(&before), None, "it was asked for the one before");
    assert!(fails(&looks_at(&bench.gateway, pi).mark).is_some());
    assert!(fails(&before).is_some(), "it still stands");
}
