use super::*;
use crate::gateway::components::usage::Book;
use crate::gateway::{
    bench::{Bench, allow, project, summary},
    changes::{Op, Signed},
};
use meh_link::{
    api::{Report, WorkerInfo, agents::Models},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    profile::{Account, Harness},
    quota::Reading,
};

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
    let many = (0..500).map(|n| model(&format!("m{n}")));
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
            let id = device(at);
            let device = Introduction {
                id,
                key: DeviceKey::generate().public(),
                name: format!("gpu-0{at}"),
                kind: DeviceKind::Computer,
            };
            bench.gateway.set(Op::Device { device }).unwrap();
            links.insert(id, bench.gateway.link(id).0);
            id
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
        };
        let harness = Harness::Codex;
        let profile = Op::Profile {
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
    let (_, mut news) = office.bench.gateway.core().index.follow();
    let of = |id| list("1.0.0", [usual(id)]);
    office.says(a, [(plan, of("big")), (other, of("big"))]);
    let heard = std::iter::from_fn(|| news.try_recv().ok()).count();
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
    let (app, key) = (device(9), DeviceKey::generate());
    let laptop = Introduction {
        id: app,
        key: key.public(),
        name: "laptop".into(),
        kind: DeviceKind::App,
    };
    let gateway = &office.bench.gateway;
    gateway.set(Op::Device { device: laptop }).unwrap();
    let home = Op::ProfileGroup {
        id: theirs,
        group: group("Home"),
    };
    let work = Op::DeviceGroup {
        id: worker,
        group: group("Work"),
    };
    let groups = Signed::all([home, work], None, app, &key);
    gateway.change(app, &groups).unwrap();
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
    gateway.set(Op::ProfileGone { id: other }).unwrap();
    assert_eq!(office.models().keys().collect::<Vec<_>>(), [&plan]);
    gateway.set(Op::DeviceGone { id: a }).unwrap();
    assert_eq!(office.models()[&plan].said_by, [b].into());

    let of = || list("1.0.0", [usual("big")]);
    office.says(b, [(plan, of()), (other, of())]);
    assert_eq!(office.models().len(), 1, "it's gone for good");
    gateway.set(Op::DeviceGone { id: b }).unwrap();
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
    let no_threads = Op::DeviceThreads {
        id: worker,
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
        project: ProjectId::made_at(1),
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
