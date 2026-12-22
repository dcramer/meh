use super::*;
use crate::extensions::setting_up::{Begins, sets_up};
use meh_link::{
    api::{
        WorkerInfo,
        extensions::{ExtensionThere, SetsUp},
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device as Paired, Profile, Project, setting::Setting as _},
};
use meh_proto::{
    extension::{Fix, Kept, Lack, Package, Works},
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};
use serde_json::{Value, json};

const PHONE: &str = "own:phone";

struct Bench {
    index: Index,
}

fn missing(what: &str, fix: Fix) -> Works {
    let what = what.to_owned();
    Works::Missing { what, fix }
}

fn slow(fix: Fix) -> Works {
    let what = "Slow without its card".to_owned();
    Works::Ready {
        but: Some(Lack { what, fix }),
    }
}

fn an_agent_can() -> Fix {
    Fix {
        setup: Some("Run the installer.".to_owned()),
        ..Fix::default()
    }
}

impl Bench {
    fn new(devices: &[(&str, &str, Works)]) -> Self {
        Self::of(json!({"api": 1, "name": "Phone", "checks": true}), devices)
    }

    fn of(ours: Value, devices: &[(&str, &str, Works)]) -> Self {
        let manifest = json!({"name": "phone", "extensions": {"tools.meh": ours}});
        let mut package = Package::new(manifest.to_string(), "");
        let server = json!({"mcpServers": {"phone": {"command": "node"}}});
        let files = &mut package.files;
        files.insert("mcp.json".to_owned(), server.to_string().into());
        let mut index = Index::default();
        let kept = Kept::without_files(&package);
        index.state.extensions.insert(PHONE.to_owned(), kept);
        for (at, (name, system, works)) in devices.iter().enumerate() {
            let id = DeviceId::made_at(at as u64 + 1);
            let key = DeviceKey::generate().public();
            let device = Paired::new((*name).to_owned(), DeviceKind::Computer, key);
            index.state.devices.insert(id, device);
            let mut info = WorkerInfo {
                online: true,
                system: (*system).to_owned(),
                ..WorkerInfo::default()
            };
            let there = ExtensionThere {
                installation: None,
                works: works.clone(),
                check: Check::Over,
            };
            info.extensions.checked = Some([(PHONE.to_owned(), there)].into());
            index.workers.insert(id, info);
        }
        Self { index }
    }

    fn id() -> ExtensionId {
        PHONE.parse().unwrap()
    }

    fn device(&self, name: &str) -> DeviceId {
        let mut all = self.index.state.devices.iter();
        *all.find(|(_, its)| its.name == name).unwrap().0
    }

    fn only(&mut self, names: &[&str]) {
        let devices = names.iter().map(|name| self.device(name)).collect();
        self.runs_on(RunsOn::Only { devices });
    }

    fn runs_on(&mut self, runs_on: RunsOn) {
        let extension = PHONE.to_owned();
        let change = Change::ExtensionRunsOn { extension, runs_on };
        change.apply(&mut self.index.state, 1).unwrap();
    }

    fn list(&self) -> String {
        let says = in_the_list(&self.index, Self::id());
        says.map(|its| drawn(&its)).unwrap_or_default()
    }

    fn rows(&self) -> Vec<String> {
        let its = Where::of(&self.index, Self::id()).unwrap();
        let rows = its.devices.iter().map(|its| {
            let tick = match its.ticked {
                Some(true) => "[x]",
                Some(false) => "[ ]",
                None => "",
            };
            let does = match its.does {
                Does::Nothing => "",
                Does::SetUp => "(Set up)",
                Does::Open(_) => "(Open)",
                Does::CheckAgain => "(Check)",
            };
            let all = [tick, &its.name, &drawn(&its.says), does];
            let all = all.into_iter().filter(|part| !part.is_empty());
            all.collect::<Vec<_>>().join(" ")
        });
        rows.collect()
    }
}

fn drawn(its: &Says) -> String {
    let mark = match its.mark {
        Mark::Nothing => "",
        Mark::NeedsYou => "! ",
        Mark::Working => "~ ",
    };
    format!("{mark}{}", its.words)
}

#[test]
fn the_list_says_one_thing_and_names_those_that_can_run_it() {
    let lacks = || missing("KVM", an_agent_can());
    let mut bench = Bench::new(&[
        ("atlas", "linux", Works::READY),
        ("forge", "linux", Works::READY),
        ("mini", "macos", Works::READY),
    ]);
    assert_eq!(bench.list(), "Every device");
    bench.runs_on(RunsOn::Tag { tag: "gpu".into() });
    assert_eq!(bench.list(), "Tagged gpu");
    bench.only(&["atlas", "forge"]);
    assert_eq!(bench.list(), "atlas and forge");
    bench.only(&["atlas", "forge", "mini"]);
    assert_eq!(bench.list(), "3 devices");
    bench.only(&[]);
    assert_eq!(bench.list(), "No device");
    bench.index.state.extensions_off.insert(PHONE.to_owned());
    assert_eq!(bench.list(), "", "its switch says so");

    let ready = Works::READY;
    let some = Bench::new(&[("atlas", "linux", ready), ("forge", "linux", lacks())]);
    assert_eq!(some.list(), "atlas");
    let mut none = Bench::new(&[("atlas", "linux", lacks()), ("forge", "linux", lacks())]);
    assert_eq!(none.list(), "! Needs setup");
    none.index.state.extensions.clear();
    assert_eq!(none.list(), "");
}

#[test]
fn one_for_a_mac_has_a_box_only_where_it_could_run() {
    let ours = json!({"api": 1, "checks": true, "needs": "mac"});
    let devices = [
        ("atlas", "linux", Works::Unknown),
        ("mini", "macos", Works::READY),
    ];
    let bench = Bench::of(ours.clone(), &devices);
    assert_eq!(bench.list(), "Every Mac");
    assert_eq!(bench.rows(), ["[x] mini Ready", "atlas Needs a Mac"]);
    assert_eq!(once_added(&bench.index, Bench::id()), OnceAdded::IsDone);
    assert_eq!(Bench::of(ours, &devices[..1]).list(), "Needs a Mac");
}

#[test]
fn every_mac_and_those_tagged_mac_are_one_choice() {
    let ours = json!({"api": 1, "checks": true, "needs": "mac"});
    let devices = [
        ("atlas", "linux", Works::Unknown),
        ("mini", "macos", Works::READY),
    ];
    let mut bench = Bench::of(ours, &devices);
    for (name, tags) in [("atlas", ["linux", "gpu"]), ("mini", ["mac", "arm64"])] {
        let device = bench.device(name);
        let info = bench.index.workers.get_mut(&device).unwrap();
        info.tags = tags.map(str::to_owned).into();
    }
    let offered = |bench: &Bench| {
        let its = Where::of(&bench.index, Bench::id()).unwrap();
        let tags = its.tags.into_iter().map(|its| its.words);
        (its.words, its.every.is_on, tags.collect::<Vec<_>>())
    };
    let every = ("Every Mac".to_owned(), true, vec!["arm64".to_owned()]);
    assert_eq!(offered(&bench), every);
    bench.runs_on(RunsOn::Tag { tag: "mac".into() });
    assert_eq!(offered(&bench), every, "picked before it was one");
    assert_eq!(bench.list(), "Every Mac");
}

#[test]
fn a_lone_device_is_set_up_only_if_its_check_says_it_lacks_something() {
    let is = |works: Works| {
        let bench = Bench::new(&[("atlas", "linux", works)]);
        once_added(&bench.index, Bench::id())
    };
    assert_eq!(is(Works::Unknown), OnceAdded::Waits);
    assert_eq!(is(Works::READY), OnceAdded::IsDone);
    assert_eq!(is(missing("KVM", an_agent_can())), OnceAdded::SetsUp);
    let mut away = Bench::new(&[("atlas", "linux", Works::Unknown)]);
    let atlas = away.device("atlas");
    away.index.workers.get_mut(&atlas).unwrap().online = false;
    let when_away = once_added(&away.index, Bench::id());
    assert_eq!(when_away, OnceAdded::IsDone, "nobody can tell now");
}

#[test]
fn a_device_says_what_it_lacks_and_is_only_loud_if_you_picked_it() {
    let mut bench = Bench::new(&[
        ("atlas", "linux", Works::READY),
        ("forge", "linux", missing("KVM", an_agent_can())),
        ("mini", "macos", missing("a wheel", Fix::default())),
    ]);
    let quiet = [
        "[x] atlas Ready",
        "[x] forge Needs KVM (Set up)",
        "[x] mini Needs a wheel (Check)",
    ];
    assert_eq!(bench.rows(), quiet);
    assert_eq!(once_added(&bench.index, Bench::id()), OnceAdded::SetsUp);
    assert!(works_somewhere(&bench.index, Bench::id()));
    bench.only(&["atlas", "forge"]);
    let loud = [
        "[x] atlas Ready",
        "[x] forge ! Needs KVM (Set up)",
        "[ ] mini",
    ];
    assert_eq!(bench.rows(), loud);
    assert_eq!(bench.list(), "! Needs setup");

    let forge = bench.device("forge");
    let its = Where::of(&bench.index, Bench::id()).unwrap();
    assert_eq!((&*its.words, its.only.is_on), ("Only these", true));
    let change = its.ticks(Bench::id(), forge, false);
    change.apply(&mut bench.index.state, 1).unwrap();
    assert_eq!(bench.list(), "atlas");
}

#[test]
fn one_that_works_but_could_be_better_says_so_quietly() {
    let mut bench = Bench::new(&[
        ("atlas", "linux", slow(an_agent_can())),
        ("forge", "linux", slow(Fix::default())),
    ]);
    bench.only(&["atlas", "forge"]);
    let rows = [
        "[x] atlas Slow without its card (Set up)",
        "[x] forge Slow without its card",
    ];
    assert_eq!(bench.rows(), rows);
    assert_eq!(bench.list(), "atlas and forge");
    assert!(works_somewhere(&bench.index, Bench::id()));
    let its = |name| lacks(&bench.index, Bench::id(), bench.device(name)).unwrap();
    assert!(its("atlas").works);
    assert_eq!(its("atlas").about, "It works. Slow without its card.");

    let alone = Bench::new(&[("atlas", "linux", slow(an_agent_can()))]);
    assert_eq!(once_added(&alone.index, Bench::id()), OnceAdded::SetsUp);
}

#[test]
fn a_check_that_failed_says_so_and_one_thats_away_is_quiet() {
    let mut bench = Bench::new(&[
        ("atlas", "linux", Works::READY),
        ("forge", "linux", missing("KVM", an_agent_can())),
    ]);
    bench.only(&["atlas", "forge"]);
    let [atlas, forge] = ["atlas", "forge"].map(|name| bench.device(name));
    let atlas = bench.index.workers.get_mut(&atlas).unwrap();
    let there = atlas.extensions.checked.as_mut().unwrap();
    let why = "it took too long".to_owned();
    there.get_mut(PHONE).unwrap().check = Check::Failed { why };
    bench.index.workers.get_mut(&forge).unwrap().online = false;
    let rows = [
        "[x] atlas Couldn't check: it took too long (Check)",
        "[x] forge Needs KVM (Set up)",
    ];
    assert_eq!(bench.rows(), rows);
    assert_eq!(bench.list(), "atlas");
}

#[test]
fn every_tag_of_a_device_can_be_picked_but_not_an_extensions_own() {
    let mut bench = Bench::new(&[("atlas", "linux", Works::READY)]);
    let atlas = bench.device("atlas");
    let its = bench.index.state.devices.get_mut(&atlas).unwrap();
    its.tags = ["gpu".to_owned()].into();
    bench.index.workers.get_mut(&atlas).unwrap().tags = ["linux".to_owned()].into();
    bench.runs_on(RunsOn::Tag { tag: "old".into() });
    let its = Where::of(&bench.index, Bench::id()).unwrap();
    let tags: Vec<_> = its.tags.iter().map(|it| (&*it.words, it.is_on)).collect();
    assert_eq!(tags, [("gpu", false), ("linux", false), ("old", true)]);
}

#[test]
fn an_agent_sets_up_a_device_in_a_thread_there_that_says_what_its_for() {
    let mut bench = Bench::new(&[("forge", "linux", missing("KVM", an_agent_can()))]);
    let forge = bench.device("forge");
    let begins = |index: &Index| sets_up(index, Bench::id(), forge, 5);
    assert_eq!(begins(&bench.index), Begins::NoProfile);
    let chats = Project {
        is_for_chats: true,
        ..Project::default()
    };
    let project = ProjectId::made_at(1);
    bench.index.state.projects.insert(project, chats);
    let its = bench.index.workers.get_mut(&forge).unwrap();
    its.projects.has = [project].into();
    assert_eq!(begins(&bench.index), Begins::NoProfile, "nobody to do it");
    let profile = Profile {
        name: "Work".into(),
        harness: Harness::Codex,
        account: Account::key("sk-good-4f2a"),
        group: None,
    };
    let its = ProfileId::made_at(1);
    bench.index.state.profiles.insert(its, profile);
    let on_it = bench.index.workers.get_mut(&forge).unwrap();
    on_it.agents.profiles = [its].into();
    let Begins::Starts(start) = begins(&bench.index) else {
        panic!("{:?}", begins(&bench.index));
    };
    assert_eq!(start.title.as_deref(), Some("Set up Phone"));
    let its = SetsUp::noted(&start.notes).unwrap();
    assert_eq!((&*its.extension, its.device), (PHONE, forge));
    let words = format!("{:?}", start.content);
    assert!(words.contains("It needs KVM") && words.contains("Run the installer."));
    assert!(words.contains("Ask me before you install"));

    let its = bench.index.workers.get_mut(&forge).unwrap();
    let there = its.extensions.checked.as_mut().unwrap();
    there.get_mut(PHONE).unwrap().works = slow(an_agent_can());
    let Begins::Starts(start) = begins(&bench.index) else {
        panic!("{:?}", begins(&bench.index));
    };
    let words = format!("{:?}", start.content);
    assert!(words.contains("It works, but this could be better: Slow without its card."));

    let its = bench.index.workers.get_mut(&forge).unwrap();
    let there = its.extensions.checked.as_mut().unwrap();
    there.get_mut(PHONE).unwrap().works = Works::READY;
    assert!(matches!(begins(&bench.index), Begins::Cant(_)));
}

#[test]
fn right_after_its_added_it_checks_then_works_or_says_what_it_needs() {
    let lacks = || missing("Xcode", an_agent_can());
    let since = |bench: &Bench| since_added(&bench.index, Bench::id());
    let mut bench = Bench::new(&[("mini", "macos", lacks())]);
    let needs = |words: &str, only_on| SinceAdded::NeedsYou {
        words: words.to_owned(),
        only_on,
    };
    let mini = bench.device("mini");
    assert_eq!(since(&bench), needs("Needs Xcode", Some(mini)));

    let its = &mut bench.index.workers.get_mut(&mini).unwrap().extensions;
    let checked = its.checked.replace([].into());
    assert_eq!(since(&bench), SinceAdded::Checking);
    let its = &mut bench.index.workers.get_mut(&mini).unwrap().extensions;
    its.checked = checked;
    let there = its.checked.as_mut().unwrap().get_mut(PHONE).unwrap();
    there.works = Works::READY;
    assert_eq!(since(&bench), SinceAdded::Works);

    let both = Bench::new(&[("mini", "macos", lacks()), ("studio", "macos", lacks())]);
    assert_eq!(since(&both), needs("Needs setup", None));
    let one = Bench::new(&[
        ("mini", "macos", lacks()),
        ("studio", "macos", Works::READY),
    ]);
    assert_eq!(since(&one), SinceAdded::Works);
}
