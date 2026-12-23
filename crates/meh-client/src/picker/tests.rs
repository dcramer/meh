use super::*;
use meh_link::{
    api::{WorkerInfo, settings::Change},
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device, setting::Setting as _},
};
use meh_proto::extension::{Kept, Package};
use serde_json::json;

const PHONE: &str = "own:phone";

struct Bench {
    index: Index,
}

impl Bench {
    fn new() -> Self {
        Self {
            index: Index::default(),
        }
    }

    fn with_projects(names: &[(&str, Option<&str>)]) -> Self {
        let mut bench = Self::new();
        for (at, (name, group)) in names.iter().enumerate() {
            let project = Project {
                name: (*name).to_owned(),
                group: group.map(str::to_owned),
                is_for_chats: name.starts_with("Chats"),
                ..Project::default()
            };
            let id = ProjectId::made_at(at as u64 + 1);
            bench.index.state.projects.insert(id, project);
        }
        bench
    }

    fn with_devices(needs: Option<&str>, devices: &[(&str, &str, &[&str])]) -> Self {
        let mut bench = Self::new();
        let ours =
            json!({"api": 11, "name": "Phone", "server": {"check": true, "platform": needs}});
        let manifest = json!({"name": "phone", "extensions": {"tools.meh": ours}});
        let mut package = Package::new(manifest.to_string(), "");
        let server = json!({"mcpServers": {"phone": {"command": "node"}}});
        let files = &mut package.files;
        files.insert("mcp.json".to_owned(), server.to_string().into());
        let kept = Kept::without_files(&package);
        let state = &mut bench.index.state;
        state.extensions.insert(PHONE.to_owned(), kept);
        for (at, (name, system, tags)) in devices.iter().enumerate() {
            let id = DeviceId::made_at(at as u64 + 1);
            let key = DeviceKey::generate().public();
            let device = Device::new((*name).to_owned(), DeviceKind::Computer, key);
            bench.index.state.devices.insert(id, device);
            let info = WorkerInfo {
                online: true,
                system: (*system).to_owned(),
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                ..WorkerInfo::default()
            };
            bench.index.workers.insert(id, info);
        }
        bench
    }

    fn runs_on(&self) -> Choice {
        let runs_on = self.index.state.runs_on(PHONE).clone();
        Choice::RunsOn(PHONE.parse().unwrap(), runs_on)
    }

    fn picks(&self, picker: &mut Picker, name: &str) {
        let lines = picker.lines(&self.index, true);
        let mut all = lines.all.iter().chain(&lines.each).chain(&lines.together);
        let pick = all.find(|line| line.name == name).unwrap().pick.clone();
        picker.flip(&self.index, &pick);
    }

    fn after(&self, now: Choice, picks: &[&str]) -> Choice {
        let mut picker = Picker::new(&self.index, now);
        for name in picks {
            self.picks(&mut picker, name);
        }
        picker.changed(&self.index).expect("it changed").1
    }

    fn says(&self, now: Choice, picks: &[&str]) -> String {
        self.after(now, picks).words(&self.index)
    }
}

fn drawn(lines: Lines) -> Vec<String> {
    let all = lines.all.into_iter().chain(lines.each);
    let all = all.chain(lines.together);
    let drawn = all.map(|line| {
        let tick = match (line.could_be_on, line.is_on) {
            (false, _) => "",
            (_, true) => "[x]",
            (_, false) => "[ ]",
        };
        let parts = [tick, &line.name, &line.says];
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join(" ")
    });
    drawn.collect()
}

fn everywhere() -> Choice {
    Choice::UsedIn(UsedIn::default())
}

#[test]
fn projects_chats_and_groups_are_said_in_a_line() {
    let bench = Bench::with_projects(&[
        ("Chats", None),
        ("Chats in Work", Some("Work")),
        ("billing", Some("Work")),
        ("infra", Some("Work")),
        ("notes", None),
        ("site", None),
    ]);
    let says = |picks: &[&str]| bench.says(everywhere(), picks);
    assert_eq!(everywhere().words(&bench.index), "Chats and all projects");
    assert_eq!(says(&["notes"]), "Chats and all projects, not notes");
    assert_eq!(says(&["Work"]), "Chats and all projects, not Work");
    assert_eq!(says(&["Chats"]), "All projects");
    assert_eq!(says(&["All", "Chats"]), "Chats");
    assert_eq!(says(&["All", "Work"]), "Work");
    assert_eq!(says(&["All", "Work", "infra"]), "Work, not infra");
    assert_eq!(says(&["All", "Work", "Chats in Work"]), "Projects in Work");
    let many = ["All", "Chats", "notes", "site", "billing"];
    assert_eq!(says(&many), "Chats, billing and 2 more");
}

#[test]
fn closing_it_with_nothing_picked_or_nothing_changed_keeps_what_was() {
    let bench = Bench::with_projects(&[("notes", None)]);
    let mut picker = Picker::new(&bench.index, everywhere());
    assert_eq!(picker.clone().changed(&bench.index), None);
    bench.picks(&mut picker, "All");
    assert_eq!(
        picker.clone().changed(&bench.index),
        None,
        "nothing is picked"
    );
    bench.picks(&mut picker, "All");
    assert_eq!(picker.changed(&bench.index), None, "it's as it was");
}

#[test]
fn what_a_group_has_is_listed_also_while_it_has_nothing_yet() {
    let bench = Bench::with_projects(&[("notes", None)]);
    let only_chats = json!({"group": "Work", "projects": false});
    let used_in = Choice::UsedIn(serde_json::from_value(only_chats).unwrap());
    let mut picker = Picker::new(&bench.index, used_in);
    let shown = drawn(picker.lines(&bench.index, false));
    let lines = [
        "[ ] All",
        "[ ] Chats",
        "[x] Chats in Work",
        "[ ] notes",
        "[ ] Work",
    ];
    assert_eq!(shown, lines);
    bench.picks(&mut picker, "Chats in Work");
    assert_eq!(picker.changed(&bench.index), None, "nothing is picked");
}

#[test]
fn whats_off_stays_off_when_all_goes_off_and_on() {
    let bench = Bench::with_projects(&[("notes", None), ("site", None)]);
    let but_notes = bench.after(everywhere(), &["notes"]);
    let mut picker = Picker::new(&bench.index, but_notes);
    bench.picks(&mut picker, "All");
    bench.picks(&mut picker, "All");
    assert_eq!(picker.changed(&bench.index), None);
}

#[test]
fn a_long_one_starts_with_what_differs_and_moves_nothing_while_its_open() {
    let names: Vec<_> = (b'a'..=b'k').map(|it| (it as char).to_string()).collect();
    let projects: Vec<_> = names.iter().map(|name| (name.as_str(), None)).collect();
    let bench = Bench::with_projects(&projects);
    let mut picker = Picker::new(&bench.index, bench.after(everywhere(), &["j"]));
    assert!(picker.is_long(&bench.index));
    let shown = |picker: &Picker| drawn(picker.lines(&bench.index, false));
    let first = [
        "[x] All",
        "[x] Chats",
        "[ ] j",
        "[x] a",
        "[x] b",
        "[x] c",
        "[x] d",
    ];
    assert_eq!(shown(&picker), first);
    for name in ["j", "b"] {
        bench.picks(&mut picker, name);
    }
    let then = [
        "[x] All",
        "[x] Chats",
        "[x] j",
        "[x] a",
        "[ ] b",
        "[x] c",
        "[x] d",
    ];
    assert_eq!(shown(&picker), then);
    assert_eq!(picker.lines(&bench.index, true).each.len(), 12);
}

#[test]
fn devices_and_tags_are_picked_alike_and_the_choice_is_saved() {
    let mut bench = Bench::with_devices(
        None,
        &[
            ("air", "macos", &["mac"]),
            ("maximus", "linux", &["linux"]),
            ("truckee", "linux", &["linux", "gpu"]),
        ],
    );
    assert_eq!(bench.runs_on().words(&bench.index), "All devices");
    let mut picker = Picker::new(&bench.index, bench.runs_on());
    for name in ["All devices", "linux", "maximus"] {
        bench.picks(&mut picker, name);
    }
    let shown = [
        "[ ] All devices",
        "[ ] air",
        "[ ] maximus",
        "[x] truckee",
        "[ ] gpu",
        "[x] linux",
        "[ ] mac",
    ];
    assert_eq!(drawn(picker.lines(&bench.index, false)), shown);
    let (from, to) = picker.changed(&bench.index).unwrap();
    assert_eq!(to.words(&bench.index), "Tagged linux, not maximus");
    let (Choice::RunsOn(_, from), Choice::RunsOn(_, runs_on)) = (from, to) else {
        panic!("it's about devices")
    };
    let change = Change::RunExtensionOn {
        extension: PHONE.to_owned(),
        from,
        runs_on,
    };
    change.apply(&mut bench.index.state, 1).unwrap();
    change.apply(&mut bench.index.state, 1).unwrap();
    let another = Change::RunExtensionOn {
        extension: PHONE.to_owned(),
        from: RunsOn::EVERY,
        runs_on: RunsOn::tagged("gpu".to_owned()),
    };
    let refused = another.apply(&mut bench.index.state, 1).unwrap_err();
    assert_eq!(refused.to_string(), "where it runs was just changed");
}

#[test]
fn one_for_a_mac_is_about_macs() {
    let mut bench = Bench::with_devices(
        Some("mac"),
        &[
            ("atlas", "linux", &["linux"]),
            ("mini", "macos", &["mac", "arm64"]),
        ],
    );
    let shown = |bench: &Bench| {
        let picker = Picker::new(&bench.index, bench.runs_on());
        let lines = drawn(picker.lines(&bench.index, false));
        (bench.runs_on().words(&bench.index), lines)
    };
    let every = shown(&bench);
    let lines = ["[x] All Macs", "[x] mini", "atlas Needs a Mac", "[x] arm64"];
    assert_eq!(
        (&*every.0, &*every.1),
        ("All Macs", &lines.map(str::to_owned)[..])
    );
    let mac = RunsOn::tagged("mac".to_owned());
    bench.index.state.runs_on.insert(PHONE.to_owned(), mac);
    assert_eq!(shown(&bench), every, "picked before it was one");
}
