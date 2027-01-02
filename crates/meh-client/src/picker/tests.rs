use super::*;
use meh_link::{
    api::{
        WorkerInfo,
        extensions::view_model::{OneDevice, StatusBadge},
        settings::Change,
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{ChatRoom, Device, setting::Setting as _},
};
use meh_proto::extension::{InstalledExtension, Package, Runs};
use meh_proto::id::ChatId;
use serde_json::json;

const PHONE: &str = "own:phone";

struct Bench {
    index: Index,
    runs: DeviceSelectionView,
}

impl Bench {
    fn new() -> Self {
        Self {
            index: Index::default(),
            runs: DeviceSelectionView::default(),
        }
    }

    fn with_projects(names: &[(&str, Option<&str>)]) -> Self {
        let mut bench = Self::new();
        for (at, (name, group)) in names.iter().enumerate() {
            let group = group.map(str::to_owned);
            let id = ProjectId::made_at(at as u64 + 1);
            if name.starts_with("Chats") {
                let room = ChatRoom {
                    group,
                    ..ChatRoom::default()
                };
                let chats = &mut bench.index.state.chats;
                chats.insert(ChatId::from_project(id), room);
                continue;
            }
            let project = Project {
                name: (*name).to_owned(),
                group,
                ..Project::default()
            };
            bench.index.state.projects.insert(id, project);
        }
        bench
    }

    fn with_devices(needs: Option<&str>, devices: &[(&str, &str, &[&str])]) -> Self {
        let mut bench = Self::new();
        let package = Package::new(r#"{"name": "phone"}"#, "");
        let mut kept = InstalledExtension::without_files(&package);
        kept.program = Some(Runs {
            name: "phone".to_owned(),
            command: "node".to_owned(),
        });
        let state = &mut bench.index.state;
        state.extensions.insert(PHONE.to_owned(), kept);
        bench.runs.all = needs.map_or("All devices", |_| "All Macs").to_owned();
        bench.runs.own_tag = needs.map(str::to_owned);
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
            let could_run = needs.is_none_or(|needs| tags.contains(&needs));
            bench.runs.devices.push(OneDevice {
                id,
                name: (*name).to_owned(),
                could_run,
                says: StatusBadge {
                    words: if could_run { "Ready" } else { "Needs a Mac" }.to_owned(),
                    tone: if could_run { Tone::Done } else { Tone::Note },
                },
                waits_for_you: false,
                is_checking: false,
                runs_there: true,
                button: None,
            });
            let tags = tags.iter().map(|tag| (*tag).to_owned());
            bench.runs.tags.extend(tags.filter(|_| could_run));
        }
        let could_run = |its: &OneDevice| !its.could_run;
        bench.runs.devices.sort_by_key(could_run);
        bench
    }

    fn runs_on(&self) -> Choice {
        let runs_on = self.index.state.runs_on(PHONE).clone();
        Choice::RunsOn(PHONE.parse().unwrap(), Box::new(self.runs.clone()), runs_on)
    }

    fn picks(&self, picker: &mut Picker, name: &str) {
        let lines = picker.lines(&self.index, true);
        let mut all = lines.all.iter().chain(&lines.each).chain(&lines.together);
        let pick = all.find(|line| line.name == name).unwrap().pick.clone();
        picker.flip(&self.index, &pick);
    }

    fn after(&self, now: Choice, picks: &[&str]) -> Choice {
        let mut picker = Picker::new(now);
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
    Choice::UsedIn(ProjectScope::default())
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
    let mut picker = Picker::new(everywhere());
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
    let mut picker = Picker::new(used_in);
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
    let mut picker = Picker::new(but_notes);
    bench.picks(&mut picker, "All");
    bench.picks(&mut picker, "All");
    assert_eq!(picker.changed(&bench.index), None);
}

#[test]
fn a_long_one_starts_with_what_differs_and_moves_nothing_while_its_open() {
    let names: Vec<_> = (b'a'..=b'k').map(|it| (it as char).to_string()).collect();
    let projects: Vec<_> = names.iter().map(|name| (name.as_str(), None)).collect();
    let bench = Bench::with_projects(&projects);
    let mut picker = Picker::new(bench.after(everywhere(), &["j"]));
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
    let mut picker = Picker::new(bench.runs_on());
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
    let (Choice::RunsOn(_, _, from), Choice::RunsOn(_, _, runs_on)) = (from, to) else {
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
        from: DeviceScope::EVERY,
        runs_on: DeviceScope::tagged("gpu".to_owned()),
    };
    let refused = another.apply(&mut bench.index.state, 1).unwrap_err();
    assert_eq!(refused.to_string(), "where it runs was just changed");
}

#[test]
fn its_devices_follow_the_newest_answer_and_what_you_picked_stays() {
    let mut bench = Bench::with_devices(None, &[("air", "macos", &[]), ("forge", "linux", &[])]);
    let mut picker = Picker::new(bench.runs_on());
    bench.picks(&mut picker, "air");
    let forge = &mut bench.runs.devices[1];
    forge.name = "anvil".to_owned();
    forge.says = StatusBadge {
        tone: Tone::NeedsYou,
        words: "Needs KVM".to_owned(),
    };
    picker.follows(|_| None);
    let shown = |picker: &Picker| drawn(picker.lines(&bench.index, false));
    let before = ["[x] All devices", "[ ] air", "[x] forge"];
    assert_eq!(shown(&picker), before);
    picker.follows(|_| Some(bench.runs.clone()));
    let now = ["[x] All devices", "[ ] air", "[x] anvil Needs KVM"];
    assert_eq!(shown(&picker), now);
    bench.picks(&mut picker, "air");
    assert_eq!(picker.changed(&bench.index), None, "it's as it was");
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
        let picker = Picker::new(bench.runs_on());
        let lines = drawn(picker.lines(&bench.index, false));
        (bench.runs_on().words(&bench.index), lines)
    };
    let every = shown(&bench);
    let lines = ["[x] All Macs", "[x] mini", "atlas Needs a Mac", "[x] arm64"];
    assert_eq!(
        (&*every.0, &*every.1),
        ("All Macs", &lines.map(str::to_owned)[..])
    );
    let mac = DeviceScope::tagged("mac".to_owned());
    bench.index.state.runs_on.insert(PHONE.to_owned(), mac);
    assert_eq!(shown(&bench), every, "picked before it was one");
}

#[test]
fn space_projects_picker_uses_search_past_eight_and_keeps_linked_first() {
    let names: Vec<String> = (1..=100).map(|n| format!("project-{n:03}")).collect();
    let few_pairs: Vec<(&str, Option<&str>)> =
        names[..8].iter().map(|n| (n.as_str(), None)).collect();
    let few_bench = Bench::with_projects(&few_pairs);
    let few_choice = Choice::SpaceProjects {
        group: None,
        linked: BTreeSet::new(),
    };
    let few_picker = Picker::new(few_choice.clone());
    assert!(!few_picker.is_long(&few_bench.index));
    assert_eq!(few_choice.words(&few_bench.index), "Link projects");
    assert_eq!(few_picker.lines(&few_bench.index, false).each.len(), 8);

    let many_pairs: Vec<(&str, Option<&str>)> = names.iter().map(|n| (n.as_str(), None)).collect();
    let many_bench = Bench::with_projects(&many_pairs);
    let linked_id = *many_bench
        .index
        .state
        .projects
        .iter()
        .find(|(_, project)| project.name == "project-042")
        .expect("project-042")
        .0;
    let many_choice = Choice::SpaceProjects {
        group: None,
        linked: BTreeSet::from([linked_id]),
    };
    assert_eq!(many_choice.words(&many_bench.index), "1 project");
    let mut many_picker = Picker::new(many_choice);
    assert!(many_picker.is_long(&many_bench.index));
    assert_eq!(many_picker.searches(), "Search projects");

    let initial = many_picker.lines(&many_bench.index, false);
    assert!(initial.all.is_none());
    assert_eq!(initial.each.len(), LIKELY);
    assert_eq!(initial.each[0].name, "project-042");
    assert!(initial.each[0].is_on);

    assert_eq!(many_picker.lines(&many_bench.index, true).each.len(), 100);

    many_bench.picks(&mut many_picker, "project-099");
    let updated = many_picker
        .clone()
        .changed(&many_bench.index)
        .expect("adding project changes selection")
        .1;
    assert_eq!(updated.words(&many_bench.index), "2 projects");

    many_bench.picks(&mut many_picker, "project-042");
    many_bench.picks(&mut many_picker, "project-099");
    let cleared = many_picker
        .changed(&many_bench.index)
        .expect("clearing all linked projects is allowed")
        .1;
    assert_eq!(cleared.words(&many_bench.index), "Link projects");
}
