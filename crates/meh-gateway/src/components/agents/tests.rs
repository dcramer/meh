use super::*;
use crate::components::usage::Book;
use crate::test_harness::{Adds, Bench, Worker, allow, project, summary};
use meh_link::api::{
    AgentVersion, AgentsThere, GatewayRequest, Report, WorkerCommand, WorkerInfo,
    agents::{self, Models},
    background_jobs::{JobKey, JobKind},
    gateway_rpc,
    members::RemoveDevice,
    profiles::RemoveProfile,
    settings::{Change, Grouped},
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    profile::{Account, Harness},
    quota::Reading,
};
use meh_testing::until;

fn model(id: &str) -> Model {
    Model {
        id: id.into(),
        name: id.to_uppercase(),
        description: String::new(),
        efforts: vec!["low".into(), "high".into()],
        default_effort: Some("high".into()),
        is_default: false,
        is_older: false,
    }
}

fn usual(id: &str) -> Model {
    Model {
        is_default: true,
        ..model(id)
    }
}

fn list(agent: &str, models: impl IntoIterator<Item = Model>) -> ModelsSaid {
    ModelsSaid {
        agent: agent.into(),
        models: models.into_iter().collect(),
    }
}

fn device(at: u64) -> DeviceId {
    DeviceId::made_at(at)
}

fn merge<const N: usize>(all: [(DeviceId, u64, ModelsSaid); N]) -> Option<ModelsOf> {
    let all = all.map(|(device, as_of_ms, is)| (device, Said { is, as_of_ms }));
    merged(&all.into())
}

fn shown(models: &ModelsOf) -> Vec<(&str, bool, bool)> {
    let all = models.all.iter().map(|its| &its.model);
    all.map(|its| (its.id.as_str(), its.is_default, its.is_older))
        .collect()
}

#[test]
fn the_newest_agent_decides_and_what_only_others_have_comes_after_as_older() {
    let [a, b] = [1, 2].map(device);
    let renamed = Model {
        name: "Small".into(),
        ..model("small")
    };
    let newer = list("2.10.0", [renamed.clone(), usual("big")]);
    let older = list("2.9.0", [usual("old"), model("small"), model("older")]);
    let models = merge([(a, 1, newer), (b, 9, older)]).unwrap();
    let expected = [
        ("small", false, false),
        ("big", true, false),
        ("old", false, true),
        ("older", false, true),
    ];
    assert_eq!(shown(&models), expected);
    assert_eq!(models.all[0].model, renamed);
    assert_eq!(models.said_by, [a, b].into());
    let on: Vec<_> = models.all.into_iter().map(|its| its.only_on).collect();
    let [only_a, only_b] = [a, b].map(|its| Some([its].into()));
    assert_eq!(on, [None, only_a, only_b.clone(), only_b]);
}

#[test]
fn of_two_alike_who_said_it_last_decides_and_an_odd_version_is_the_oldest() {
    let [a, b] = [1, 2].map(device);
    let first = |all| merge(all).unwrap().all.remove(0).model.id;
    let of = |agent, id| list(agent, [model(id)]);
    let alike = [(a, 5, of("1.0.0", "a")), (b, 4, of("1.0.0", "b"))];
    assert_eq!(first(alike), "a");
    let odd = [(a, 1, of("0.0.1", "a")), (b, 9, of("nightly", "b"))];
    assert_eq!(first(odd), "a");
    assert_eq!(merge([]), None);
}

#[test]
fn large_catalogs_keep_their_order_and_device_availability() {
    let [a, b] = [1, 2].map(device);
    let many = (0..450).map(|n| model(&format!("m{n}")));
    let newer = cleaned(list("2.0.0", many)).unwrap();
    let older = list("1.0.0", [model("m449"), usual("other")]);
    let models = merge([(b, 1, older), (a, 2, newer)]).unwrap();
    assert_eq!(models.all.len(), 451);
    assert_eq!(models.all[448].only_on, Some([a].into()));
    assert_eq!(models.all[449].model.id, "m449");
    assert_eq!(models.all[449].only_on, None);
    assert_eq!(models.all[450].only_on, Some([b].into()));
    assert!(models.all[450].model.is_older);
}

#[test]
fn merged_models_intersect_efforts_across_workers() {
    let [a, b] = [1, 2].map(device);
    let newer_shared = Model {
        efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
        default_effort: Some("max".into()),
        ..usual("shared")
    };
    let older_shared = Model {
        efforts: vec!["low".into(), "medium".into(), "high".into()],
        default_effort: Some("high".into()),
        ..model("shared")
    };
    let newer_no_overlap = Model {
        efforts: vec!["fast".into(), "deep".into()],
        default_effort: Some("deep".into()),
        ..model("no-overlap")
    };
    let older_no_overlap = Model {
        efforts: vec![],
        default_effort: None,
        ..model("no-overlap")
    };
    let only_a_model = Model {
        efforts: vec!["low".into(), "max".into()],
        default_effort: Some("max".into()),
        ..model("only-a")
    };
    let newer = list("2.0.0", [newer_shared, newer_no_overlap, only_a_model]);
    let older = list("1.5.0", [older_shared, older_no_overlap]);
    let models = merge([(a, 2, newer), (b, 1, older)]).unwrap();

    let shared = &models.all[0];
    assert_eq!(shared.model.id, "shared");
    assert_eq!(shared.only_on, None);
    assert_eq!(shared.model.efforts, ["low", "medium", "high"]);
    assert_eq!(shared.model.default_effort.as_deref(), Some("high"));

    let no_overlap = &models.all[1];
    assert_eq!(no_overlap.model.id, "no-overlap");
    assert_eq!(no_overlap.only_on, None);
    assert!(no_overlap.model.efforts.is_empty());
    assert_eq!(no_overlap.model.default_effort, None);

    let only_a = &models.all[2];
    assert_eq!(only_a.model.id, "only-a");
    assert_eq!(only_a.only_on, Some([a].into()));
    assert_eq!(only_a.model.efforts, ["low", "max"]);
    assert_eq!(only_a.model.default_effort.as_deref(), Some("max"));

    let mut online = BTreeSet::new();
    online.insert(a);
    let with_offline_b = merged_with_online(
        &[
            (
                a,
                Said {
                    is: list(
                        "2.0.0",
                        [Model {
                            efforts: vec!["low".into(), "high".into(), "max".into()],
                            default_effort: Some("max".into()),
                            ..usual("shared")
                        }],
                    ),
                    as_of_ms: 2,
                },
            ),
            (
                b,
                Said {
                    is: list(
                        "1.5.0",
                        [Model {
                            efforts: vec!["low".into(), "high".into()],
                            default_effort: Some("high".into()),
                            ..model("shared")
                        }],
                    ),
                    as_of_ms: 1,
                },
            ),
        ]
        .into(),
        Some(&online),
    )
    .unwrap();
    assert_eq!(with_offline_b.all[0].model.efforts, ["low", "high", "max"]);
    assert_eq!(
        with_offline_b.all[0].model.default_effort.as_deref(),
        Some("max")
    );

    let profile_id = ProfileId::made_at(1);
    let mut index = Index::default();
    index.state.profiles.insert(
        profile_id,
        meh_link::shared::Profile {
            name: "Work".into(),
            harness: Harness::Codex,
            account: Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            },
            group: None,
        },
    );
    let mut info_a = WorkerInfo {
        online: true,
        ..WorkerInfo::default()
    };
    info_a.agents.installed = vec![Harness::Codex.reported_as().to_owned()];
    let mut info_b = WorkerInfo {
        online: true,
        ..WorkerInfo::default()
    };
    info_b.agents.missing.insert(
        Harness::Codex.reported_as().to_owned(),
        meh_link::api::agents::AgentMissing::default(),
    );
    index.workers.insert(a, info_a);
    index.workers.insert(b, info_b);
    let by: SaidBy = [
        (
            a,
            Said {
                is: list(
                    "2.0.0",
                    [Model {
                        efforts: vec!["low".into(), "high".into(), "max".into()],
                        default_effort: Some("max".into()),
                        ..usual("shared")
                    }],
                ),
                as_of_ms: 2,
            },
        ),
        (
            b,
            Said {
                is: list(
                    "1.5.0",
                    [Model {
                        efforts: vec!["low".into()],
                        default_effort: Some("low".into()),
                        ..model("shared")
                    }],
                ),
                as_of_ms: 1,
            },
        ),
    ]
    .into();
    let offered_models = offered(&index, &index.state, profile_id, &by).unwrap();
    assert_eq!(offered_models.said_by, [a].into());
    assert_eq!(offered_models.all[0].model.efforts, ["low", "high", "max"]);
}

#[test]
fn a_list_is_cut_and_cleaned_and_an_empty_one_is_none() {
    let effort = |n: usize| format!("effort-{n}");
    let long = Model {
        name: "n".repeat(500),
        description: "a\u{1b}[31mb\n".repeat(100),
        efforts: (0..50).map(effort).chain(["\n".into()]).collect(),
        default_effort: Some(effort(49)),
        ..usual("long")
    };
    let nameless = Model {
        name: " \n".into(),
        ..model("nameless")
    };
    let odd = [
        model(""),
        model(" "),
        model("a\0b"),
        model(&"i".repeat(201)),
    ];
    let many = (0..MOST_MODELS).map(|n| model(&format!("m{n}")));
    let all = odd.into_iter().chain([long, nameless, model("long")]);
    let said = cleaned(list("1.0.0\n", all.chain(many))).unwrap();
    assert_eq!(
        (said.agent.as_str(), said.models.len()),
        ("1.0.0", MOST_MODELS)
    );
    let [long, nameless, next] = &said.models[..3] else {
        panic!("{said:?}");
    };
    assert_eq!(long.name.len(), LONGEST_NAME);
    assert_eq!(long.description.chars().count(), LONGEST_DESCRIPTION);
    assert!(!long.description.contains(char::is_control));
    assert_eq!(long.efforts.len(), MOST_EFFORTS);
    assert_eq!((&long.default_effort, long.is_default), (&None, true));
    assert_eq!(
        (nameless.name.as_str(), next.id.as_str()),
        ("nameless", "m0")
    );
    assert_eq!(cleaned(list("1.0.0", [model("")])), None);
}

struct Office {
    bench: Bench,
    workers: [DeviceId; 2],
    links: BTreeMap<DeviceId, u64>,
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        bench
            .gateway
            .set(project(ProjectId::made_at(1), "api"))
            .unwrap();
        let mut links = BTreeMap::new();
        let workers = [2, 3].map(|at| {
            let worker = Worker::joins(&bench.gateway, at);
            links.insert(worker.id, worker.link);
            worker.id
        });
        Self {
            bench,
            workers,
            links,
        }
    }

    fn profile(&self, email: &str) -> ProfileId {
        let id = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: Some(email.into()),
            plan: None,
            organization: None,
        };
        let harness = Harness::Codex;
        let profile = Adds::Profile {
            id,
            harness,
            account,
        };
        self.bench.gateway.set(profile).unwrap();
        id
    }

    fn says<const N: usize>(&self, worker: DeviceId, models: [(ProfileId, ModelsSaid); N]) {
        let models = Report::Models {
            models: models.into(),
        };
        let link = self.links[&worker];
        let gateway = &self.bench.gateway;
        gateway.report(worker, link, vec![models]).unwrap();
    }

    fn models(&self) -> Models {
        let now = self.bench.gateway.index().models;
        assert_eq!(self.bench.opened_again().index().models, now);
        now
    }
}

#[test]
fn what_a_device_says_is_kept_and_what_it_no_longer_says_goes() {
    let office = Office::new();
    let [a, b] = office.workers;
    let [plan, other] = ["dana@acme.dev", "kim@acme.dev"].map(|its| office.profile(its));
    let (_, mut news) = office.bench.gateway.core().index.subscribe_with_snapshot();
    let of = |id| list("1.0.0", [usual(id)]);
    office.says(a, [(plan, of("big")), (other, of("big"))]);
    let heard = std::iter::from_fn(|| news.try_recv().ok());
    let models = |(_, its): &(_, News)| matches!(its, News::Models { .. });
    let heard = heard.filter(models).count();
    assert_eq!((heard, office.models().len()), (2, 2));

    office.says(a, [(plan, of("big")), (other, of("big"))]);
    assert!(news.try_recv().is_err(), "it's the same");
    office.says(b, [(plan, list("0.9.0", [usual("big"), model("old")]))]);
    let all = office.models();
    assert_eq!(all[&plan].said_by, [a, b].into());
    assert_eq!(all[&plan].all[1].only_on, Some([b].into()));
    let (_, heard) = news.try_recv().unwrap();
    assert!(matches!(heard, News::Models { profile, models: Some(_) } if profile == plan));

    office.says(a, [(plan, of("big"))]);
    let (_, heard) = news.try_recv().unwrap();
    assert!(matches!(heard, News::Models { profile, models: None } if profile == other));
    office.says(b, [(plan, list("0.9.0", []))]);
    let all = office.models();
    assert_eq!(all.keys().collect::<Vec<_>>(), [&plan]);
    assert_eq!(all[&plan].said_by, [a].into());
}

#[test]
fn a_device_speaks_only_for_profiles_it_could_use() {
    let office = Office::new();
    let [worker, ungrouped] = office.workers;
    let [plan, theirs] = ["dana@acme.dev", "kim@acme.dev"].map(|its| office.profile(its));
    let group = |name: &str| Some(name.to_owned());
    let gateway = &office.bench.gateway;
    let home = Change::Group {
        of: Grouped::Profile(theirs),
        group: group("Home"),
    };
    let work = Change::Group {
        of: Grouped::Device(worker),
        group: group("Work"),
    };
    gateway.set(home).unwrap();
    gateway.set(work).unwrap();
    let of = || list("1.0.0", [usual("big")]);
    office.says(worker, [(theirs, of()), (ProfileId::made_at(9), of())]);
    assert!(office.models().is_empty());
    office.says(ungrouped, [(plan, of()), (theirs, of())]);
    assert_eq!(office.models().len(), 2);
}

#[test]
fn a_list_goes_with_its_device_and_with_its_profile() {
    let office = Office::new();
    let [a, b] = office.workers;
    let [plan, other] = ["dana@acme.dev", "kim@acme.dev"].map(|its| office.profile(its));
    for worker in [a, b] {
        let of = || list("1.0.0", [usual("big")]);
        office.says(worker, [(plan, of()), (other, of())]);
    }
    let gateway = office.bench.gateway.clone();
    gateway.set(RemoveProfile { profile: other }).unwrap();
    assert_eq!(office.models().keys().collect::<Vec<_>>(), [&plan]);
    gateway.set(RemoveDevice { device: a }).unwrap();
    assert_eq!(office.models()[&plan].said_by, [b].into());

    let of = || list("1.0.0", [usual("big")]);
    office.says(b, [(plan, of()), (other, of())]);
    assert_eq!(office.models().len(), 1, "it's gone for good");
    gateway.set(RemoveDevice { device: b }).unwrap();
    assert!(office.models().is_empty());
}

#[test]
fn a_full_disk_keeps_what_was_known_and_the_device_linked() {
    let office = Office::new();
    let ([worker, _], plan) = (office.workers, office.profile("dana@acme.dev"));
    office.says(worker, [(plan, list("1.0.0", [usual("big")]))]);
    let before = office.models();
    let database = office.bench.refuse("INSERT ON models");
    let newer = || [(plan, list("2.0.0", [usual("bigger")]))];
    office.says(worker, newer());
    allow(&database);
    assert_eq!(office.models(), before);
    let info = WorkerInfo::default();
    let (gateway, link) = (&office.bench.gateway, office.links[&worker]);
    let report = Report::Info { info };
    gateway.report(worker, link, vec![report]).unwrap();
    office.says(worker, newer());
    assert_eq!(office.models()[&plan].all[0].model.id, "bigger");
}

fn reading(limit: &str, used_percent: f64, as_of_ms: u64) -> Reading {
    Reading {
        name: None,
        limit: limit.into(),
        window: "5h".into(),
        used_percent,
        resets_at_ms: None,
        as_of_ms,
    }
}

#[test]
fn the_newest_reading_of_each_limit_is_shown_and_only_for_profiles_there_are() {
    let office = Office::new();
    let gateway = &office.bench.gateway;
    let ([worker, _], profile) = (office.workers, office.profile("dana@acme.dev"));
    let removed = ProfileId::made_at(404);
    let says = |profile, readings: &[Reading]| {
        let readings = readings.to_vec();
        let quota = Report::Quota { profile, readings };
        let link = office.links[&worker];
        gateway.report(worker, link, vec![quota]).unwrap();
    };
    let (week, five) = (reading("week", 9., 5), reading("five", 40., 5));
    says(profile, &[week.clone(), reading("five", 30., 4)]);
    says(profile, &[five.clone(), reading("week", 8., 4)]);
    says(removed, std::slice::from_ref(&five));
    let shown = gateway.index().quotas;
    assert_eq!(shown, [(profile, vec![week, five])].into());
    assert_eq!(office.bench.opened_again().index().quotas, shown);
    let no_threads = Change::DeviceThreads {
        device: worker,
        on: false,
    };
    gateway.set(no_threads).unwrap();
    let later = reading("five", 95., 6);
    says(profile, std::slice::from_ref(&later));
    let shown = &gateway.index().quotas[&profile];
    assert!(shown.contains(&later), "its threads still go on");
    let book = gateway.with(|core| core.view().mine::<Book>().clone());
    assert_eq!(book.readings(0).unwrap()[&profile].len(), 2);
}

#[test]
fn a_reading_stays_when_what_came_with_it_couldnt_be_saved() {
    let office = Office::new();
    let gateway = &office.bench.gateway;
    let ([worker, _], profile) = (office.workers, office.profile("dana@acme.dev"));
    let database = office.bench.refuse("INSERT ON threads");
    let thread = Report::Thread {
        thread: ThreadId::made_at(1),
        target: ProjectId::made_at(1).into(),
        summary: Box::new(summary(profile)),
    };
    let quota = Report::Quota {
        profile,
        readings: vec![reading("five", 97., 5)],
    };
    let reports = vec![quota, thread];
    gateway
        .report(worker, office.links[&worker], reports)
        .unwrap_err();
    allow(&database);
    assert_eq!(gateway.index().quotas[&profile][0].used_percent, 97.);
    let book = gateway.with(|core| core.view().mine::<Book>().clone());
    assert_eq!(book.readings(0).unwrap()[&profile].len(), 1);
}

struct Fleet {
    bench: Bench,
    workers: Vec<Worker>,
    key: ProfileId,
}

impl Fleet {
    fn new(versions: &[&str]) -> Self {
        let bench = Bench::new();
        let key = ProfileId::made_at(1);
        let profile = Adds::Profile {
            id: key,
            harness: Harness::Codex,
            account: Account::key("sk-good-4f2a"),
        };
        bench.gateway.set(profile).unwrap();
        let at = 2..;
        let workers = at.zip(versions);
        let workers = workers.map(|(at, _)| Worker::joins(&bench.gateway, at));
        let fleet = Self {
            workers: workers.collect(),
            bench,
            key,
        };
        for (at, version) in versions.iter().enumerate() {
            fleet.has(at, version);
        }
        fleet
    }

    fn has(&self, at: usize, version: &str) {
        let of = Harness::Codex.name().to_owned();
        let its = AgentVersion {
            version: version.into(),
            ..AgentVersion::default()
        };
        let agents = AgentsThere {
            profiles: [self.key].into(),
            installed: vec![of.clone()],
            versions: [(of, its)].into(),
            ..AgentsThere::default()
        };
        let info = WorkerInfo {
            agents,
            ..WorkerInfo::default()
        };
        self.workers[at].reports(&self.bench.gateway, Report::Info { info });
    }

    fn works(&self) {
        tokio::spawn(self.bench.gateway.clone().works());
    }

    async fn is_asked(&mut self, at: usize) -> u64 {
        self.workers[at].is_asked(asks_for_models).await
    }

    fn wasnt_asked(&mut self, at: usize) -> bool {
        self.workers[at].wasnt_asked(asks_for_models)
    }

    fn says(&self, at: usize, order: u64, id: &str) {
        self.workers[at].answers(&self.bench.gateway, order, &[usual(id)]);
    }

    fn who_has(&self, id: &str) -> BTreeSet<DeviceId> {
        let index = self.bench.gateway.index();
        let ids = self.workers.iter().map(|its| its.id);
        ids.filter(|device| agents::has(&index, *device, self.key, id) == agents::Has::Yes)
            .collect()
    }

    fn ids(&self, some: &[usize]) -> BTreeSet<DeviceId> {
        some.iter().map(|at| self.workers[*at].id).collect()
    }
}

fn asks_for_models(what: &GatewayRequest) -> bool {
    matches!(what, GatewayRequest::Worker(gateway_rpc::Worker { command }) if matches!(command, WorkerCommand::Models(_)))
}

#[tokio::test]
async fn one_device_looks_for_a_shared_profiles_models_for_all_with_its_version() {
    let mut fleet = Fleet::new(&["1.0.0", "1.0.0", "2.0.0"]);
    fleet.works();
    let (first, other) = (fleet.is_asked(0).await, fleet.is_asked(2).await);
    fleet.says(0, first, "big");
    fleet.says(2, other, "bigger");
    until(
        async || fleet.who_has("big"),
        |has| *has == fleet.ids(&[0, 1]),
    )
    .await;
    until(
        async || fleet.who_has("bigger"),
        |has| *has == fleet.ids(&[2]),
    )
    .await;
    assert!(fleet.wasnt_asked(1), "the first one looked for it");

    fleet.has(0, "1.5.0");
    let newer = fleet.is_asked(0).await;
    fleet.says(0, newer, "between");
    until(
        async || fleet.who_has("between"),
        |has| *has == fleet.ids(&[0]),
    )
    .await;
    assert_eq!(fleet.who_has("big"), fleet.ids(&[1]), "its list stays");

    fleet.has(1, "2.0.0");
    assert_eq!(fleet.who_has("bigger"), fleet.ids(&[1, 2]));
    assert!(fleet.who_has("big").is_empty());
    let again = fleet.bench.opened_again().index().models;
    assert_eq!(again, fleet.bench.gateway.index().models);
    assert!((0..3).all(|at| fleet.wasnt_asked(at)), "it's known by now");
}

#[tokio::test]
async fn another_device_is_asked_when_one_cant_say() {
    let mut fleet = Fleet::new(&["1.0.0", "1.0.0"]);
    fleet.works();
    let order = fleet.is_asked(0).await;
    fleet.workers[0].refuses(&fleet.bench.gateway, order, "npm is away".into());
    let order = fleet.is_asked(1).await;
    fleet.says(1, order, "big");
    until(
        async || fleet.who_has("big"),
        |has| *has == fleet.ids(&[0, 1]),
    )
    .await;
}

#[tokio::test]
async fn devices_whose_version_isnt_known_each_look_for_themselves() {
    let mut fleet = Fleet::new(&["", ""]);
    fleet.works();
    let (one, two) = (fleet.is_asked(0).await, fleet.is_asked(1).await);
    fleet.says(0, one, "big");
    fleet.says(1, two, "small");
    until(async || fleet.who_has("big"), |has| *has == fleet.ids(&[0])).await;
    until(
        async || fleet.who_has("small"),
        |has| *has == fleet.ids(&[1]),
    )
    .await;
}

#[test]
fn what_a_device_leaves_out_of_a_shared_profile_stays() {
    let fleet = Fleet::new(&["1.0.0"]);
    let models = |models| Report::Models { models };
    let its = list("1.0.0", [usual("big")]);
    let said = models([(fleet.key, its)].into());
    fleet.workers[0].reports(&fleet.bench.gateway, said);
    fleet.workers[0].reports(&fleet.bench.gateway, models(BTreeMap::new()));
    assert_eq!(fleet.who_has("big"), fleet.ids(&[0]));
}

#[tokio::test]
async fn a_device_that_couldnt_say_goes_last_and_an_empty_list_says_nothing() {
    let mut fleet = Fleet::new(&["1.0.0"; 4]);
    fleet.works();
    let nothing: [Model; 0] = [];
    for at in 0..3 {
        let order = fleet.is_asked(at).await;
        fleet.workers[at].answers(&fleet.bench.gateway, order, &nothing);
    }
    let gateway = fleet.bench.gateway.clone();
    let couldnt_say = async || gateway.with(|core| core.view().mine::<State>().couldnt_say.len());
    until(couldnt_say, |some| *some == 3).await;
    let key = JobKey::new(JobKind::Models, format!("{}/1.0.0", fleet.key));
    gateway.with(|core| core.view().work(|work| work.again(&key)));
    let order = fleet.is_asked(3).await;
    fleet.says(3, order, "big");
    until(
        async || fleet.who_has("big"),
        |has| *has == fleet.ids(&[0, 1, 2, 3]),
    )
    .await;
}
