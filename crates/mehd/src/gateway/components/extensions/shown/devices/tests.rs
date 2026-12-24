use super::*;
use meh_link::{
    api::{States, WorkerInfo, extensions::ExtensionThere, settings::Change},
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device as Paired, setting::Setting as _},
};
use meh_proto::extension::{Fix, Kept, Lack, Package, Works};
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
        Self::of(
            json!({"api": 11, "name": "Phone", "server": {"check": true}}),
            devices,
        )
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
        let devices: Vec<_> = names.iter().map(|name| self.device(name)).collect();
        self.runs_on(RunsOn::only(devices));
    }

    fn runs_on(&mut self, runs_on: RunsOn) {
        let change = Change::RunExtensionOn {
            extension: PHONE.to_owned(),
            from: self.index.state.runs_on(PHONE).clone(),
            runs_on,
        };
        change.apply(&mut self.index.state, 1).unwrap();
    }

    fn list(&self) -> String {
        let says = in_the_list(&self.index, Self::id());
        says.map(|its| drawn(&its)).unwrap_or_default()
    }

    fn shown(&self) -> shown::Where {
        let its = Where::of(&self.index, Self::id()).unwrap();
        its.shown(Self::id(), true)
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
                Does::Install(_) => "(Try again)",
            };
            let all = [tick, &its.name, &drawn(&its.says), does];
            let all = all.into_iter().filter(|part| !part.is_empty());
            all.collect::<Vec<_>>().join(" ")
        });
        rows.collect()
    }
}

fn drawn(its: &Says) -> String {
    let mark = match its.tone {
        Tone::NeedsYou => "! ",
        Tone::Working => "~ ",
        Tone::Note | Tone::Done | Tone::Failed => "",
    };
    format!("{mark}{}", its.words)
}

#[test]
fn the_list_says_only_what_keeps_it_from_working() {
    let lacks = || missing("KVM", an_agent_can());
    let mut bench = Bench::new(&[
        ("atlas", "linux", Works::READY),
        ("forge", "linux", Works::READY),
    ]);
    assert_eq!(bench.list(), "");
    bench.only(&["atlas"]);
    assert_eq!(bench.list(), "");
    bench.only(&[]);
    assert_eq!(bench.list(), "Runs on no device");

    let ready = Works::READY;
    let some = Bench::new(&[("atlas", "linux", ready), ("forge", "linux", lacks())]);
    assert_eq!(some.list(), "", "one is enough");
    let mut none = Bench::new(&[("atlas", "linux", lacks()), ("forge", "linux", lacks())]);
    assert_eq!(none.list(), "! Needs setup");
    none.index.state.extensions.clear();
    assert_eq!(none.list(), "");
}

#[test]
fn one_for_a_mac_can_be_picked_only_where_it_could_run() {
    let ours = json!({"api": 11, "server": {"check": true, "platform": "mac"}});
    let devices = [
        ("atlas", "linux", Works::Unknown),
        ("mini", "macos", Works::READY),
    ];
    let bench = Bench::of(ours.clone(), &devices);
    assert_eq!(bench.rows(), ["[x] mini Ready", "atlas Needs a Mac"]);
    let why_nowhere = |bench: &Bench| Where::of(&bench.index, Bench::id()).unwrap().why_nowhere;
    assert_eq!(why_nowhere(&bench), None);
    assert_eq!(once_added(&bench.index, Bench::id()), OnceAdded::Done);
    let bench = Bench::of(ours, &devices[..1]);
    assert_eq!(bench.list(), "Needs a Mac");
    assert_eq!(why_nowhere(&bench).as_deref(), Some("Needs a Mac"));
}

#[test]
fn a_lone_device_is_set_up_only_if_its_check_says_it_lacks_something() {
    let is = |works: Works| {
        let bench = Bench::new(&[("atlas", "linux", works)]);
        once_added(&bench.index, Bench::id())
    };
    assert_eq!(is(Works::Unknown), OnceAdded::Waits);
    assert_eq!(is(Works::READY), OnceAdded::Done);
    assert_eq!(is(missing("KVM", an_agent_can())), OnceAdded::SetsUp);
    let mut away = Bench::new(&[("atlas", "linux", Works::Unknown)]);
    let atlas = away.device("atlas");
    away.index.workers.get_mut(&atlas).unwrap().online = false;
    let when_away = once_added(&away.index, Bench::id());
    assert_eq!(when_away, OnceAdded::Done, "nobody can tell now");
}

#[test]
fn one_thats_known_before_the_gateway_says_how_it_is_is_waited_for() {
    let devices = [
        ("atlas", "linux", Works::Unknown),
        ("forge", "linux", Works::Unknown),
    ];
    for devices in [&devices[..1], &devices[..]] {
        let mut bench = Bench::new(devices);
        bench.index.states = Some(States::default());
        let just_added = once_added(&bench.index, Bench::id());
        assert_eq!(just_added, OnceAdded::Waits);
        bench.index.states = Some(States::of(&bench.index, 1));
        let once_told = once_added(&bench.index, Bench::id());
        assert_ne!(once_told, OnceAdded::Done);
    }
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
    let could = |bench: &Bench| bench.shown().could_set_up();
    assert!(could(&bench));
    bench.only(&["atlas", "mini"]);
    assert!(!could(&bench), "an agent can't do what's left");
    bench.only(&["atlas", "forge"]);
    let loud = [
        "[x] atlas Ready",
        "[x] forge ! Needs KVM (Set up)",
        "[ ] mini",
    ];
    assert_eq!(bench.rows(), loud);
    assert_eq!(bench.list(), "! Needs setup");

    let waiting = |bench: &Bench| {
        let its = bench.shown();
        let names = its.wait_for_you().map(|its| its.name.clone());
        names.collect::<Vec<_>>()
    };
    assert_eq!(waiting(&bench), ["forge"], "nothing to do on the others");
    let its = Where::of(&bench.index, Bench::id()).unwrap();
    let for_a_phone = its.shown(Bench::id(), false);
    let mut forge = for_a_phone.wait_for_you();
    assert!(forge.next().unwrap().button.is_none(), "it only sees it");
    assert_eq!(forge.next(), None);
    bench.only(&["atlas"]);
    assert_eq!(bench.list(), "");
    assert_eq!(waiting(&bench), [""; 0]);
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
    assert_eq!(bench.list(), "");
    assert!(works_somewhere(&bench.index, Bench::id()));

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
        "[x] forge Needs KVM",
    ];
    assert_eq!(bench.rows(), rows);
    assert_eq!(bench.list(), "");
    assert!(!bench.shown().could_set_up(), "nobody is there to do it");
}

#[test]
fn every_tag_of_a_device_can_be_picked_but_not_an_extensions_own() {
    let mut bench = Bench::new(&[("atlas", "linux", Works::READY)]);
    let atlas = bench.device("atlas");
    let its = bench.index.state.devices.get_mut(&atlas).unwrap();
    its.tags = ["gpu".to_owned()].into();
    bench.index.workers.get_mut(&atlas).unwrap().tags = ["linux".to_owned()].into();
    let own = &mut bench.index.workers.get_mut(&atlas).unwrap().tags;
    own.insert("phone:ready".to_owned());
    let its = Where::of(&bench.index, Bench::id()).unwrap();
    assert_eq!(its.tags, ["gpu", "linux"].map(str::to_owned).into());
}

#[test]
fn right_after_its_added_it_checks_then_works_or_says_what_it_needs() {
    let lacks = || missing("Xcode", an_agent_can());
    let since = |bench: &Bench| since_added(&bench.index, Bench::id());
    let mut bench = Bench::new(&[("mini", "macos", lacks())]);
    let needs = |words: &str| SinceAdded::NeedsYou(words.to_owned());
    let mini = bench.device("mini");
    assert_eq!(since(&bench), needs("Needs Xcode"));

    let its = &mut bench.index.workers.get_mut(&mini).unwrap().extensions;
    let checked = its.checked.replace([].into());
    assert_eq!(since(&bench), SinceAdded::Checking);
    let its = &mut bench.index.workers.get_mut(&mini).unwrap().extensions;
    its.checked = checked;
    let there = its.checked.as_mut().unwrap().get_mut(PHONE).unwrap();
    there.works = Works::READY;
    assert_eq!(since(&bench), SinceAdded::Works);

    let both = Bench::new(&[("mini", "macos", lacks()), ("studio", "macos", lacks())]);
    assert_eq!(since(&both), needs("Needs setup"));
    let one = Bench::new(&[
        ("mini", "macos", lacks()),
        ("studio", "macos", Works::READY),
    ]);
    assert_eq!(since(&one), SinceAdded::Works);
}
