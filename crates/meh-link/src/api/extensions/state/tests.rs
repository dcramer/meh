use super::*;
use crate::{
    api::{Listed, News, extensions::SetupNote, members::ReplaceDevice, settings::Change},
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device, setting::Setting},
};
use meh_proto::{
    extension::{InstalledExtension, Package},
    id::{ProfileId, ProjectId},
};
use serde_json::json;

const PHONE: &str = "own:phone";

struct Bench {
    index: Index,
}

fn missing(what: &str) -> Works {
    Works::Missing {
        what: what.to_owned(),
        fix: Fix::default(),
    }
}

impl Bench {
    fn new(ours: serde_json::Value) -> Self {
        let manifest = json!({"name": "phone", "extensions": {"tools.meh": ours}});
        let mut package = Package::new(manifest.to_string(), "");
        let server = json!({"mcpServers": {"phone": {"command": "node"}}});
        let files = &mut package.files;
        files.insert("mcp.json".to_owned(), server.to_string().into());
        let mut index = Index::default();
        let kept = InstalledExtension::without_files(&package);
        index.state.extensions.insert(PHONE.to_owned(), kept);
        Self { index }
    }

    fn checked() -> Self {
        Self::new(json!({"api": 11, "server": {"check": true}}))
    }

    fn device(&mut self, name: &str, works: Works, check: Check) -> DeviceId {
        let id = DeviceId::made_at(self.index.state.devices.len() as u64 + 1);
        let key = DeviceKey::generate().public();
        let device = Device::new(name.to_owned(), DeviceKind::Computer, key);
        self.index.state.devices.insert(id, device);
        let mut info = WorkerInfo {
            online: true,
            system: if name == "mac" { "macos" } else { "linux" }.to_owned(),
            ..WorkerInfo::default()
        };
        let there = ExtensionThere {
            installation: None,
            works,
            check,
        };
        info.extensions.checked = Some([(PHONE.to_owned(), there)].into());
        self.index.workers.insert(id, info);
        id
    }

    fn set(&mut self, change: &impl Setting) {
        change.apply(&mut self.index.state, 1).unwrap();
    }

    fn change(&self, runs_on: DeviceScope) -> Change {
        Change::RunExtensionOn {
            extension: PHONE.to_owned(),
            from: self.index.state.runs_on(PHONE).clone(),
            runs_on,
        }
    }

    fn runs_on(&mut self, runs_on: DeviceScope) {
        let change = self.change(runs_on);
        self.set(&change);
    }

    fn tick(&mut self, device: DeviceId, on: bool) {
        let mut runs_on = self.index.state.runs_on(PHONE).clone();
        placement::turn_device(&self.index, &mut runs_on, device, on);
        self.runs_on(runs_on);
    }

    fn state(&self) -> ExtensionState {
        ExtensionState::of(&self.index, PHONE)
    }

    fn chosen(&self) -> Vec<DeviceId> {
        self.state().chosen().map(|(id, _)| id).collect()
    }

    fn tags(&self, id: DeviceId) -> bool {
        placement::tags(&self.index, id).contains("phone:ready")
    }
}

#[test]
fn a_new_check_keeps_the_last_answer_until_there_is_another() {
    let broke = || Check::Failed {
        why: "it broke".to_owned(),
    };
    for check in [Check::Over, Check::Running, broke()] {
        let mut bench = Bench::checked();
        let id = bench.device("atlas", missing("Xcode"), check.clone());
        let state = bench.state();
        assert_eq!(state.works_nowhere.as_deref(), Some("Xcode"), "{check:?}");
        assert_eq!(state.is_on(id).lacks(), Some("Xcode"));
        assert_eq!(state.on[&id].check, check);
    }
    let on = |works, check| {
        let mut bench = Bench::checked();
        let id = bench.device("atlas", works, check);
        assert!(bench.state().works_nowhere.is_none());
        bench.state().is_on(id).clone()
    };
    assert_eq!(on(Works::READY, broke()), ExtensionOn::READY);
    assert_eq!(on(Works::Unknown, Check::Running), ExtensionOn::Checking);
    assert_eq!(on(Works::Unknown, Check::Over), ExtensionOn::Unknown);
    let why = "it broke".to_owned();
    let mut unchecked = Bench::new(json!({"api": 11}));
    let id = unchecked.device("atlas", Works::READY, broke());
    let shown = &unchecked.state().on[&id];
    assert!(shown.is.is_ready() && shown.check == broke(), "{shown:?}");

    let failed = on(Works::Unknown, broke());
    assert_eq!(failed, ExtensionOn::NotChecked { why });
}

#[test]
fn one_that_isnt_chosen_has_no_tag_and_never_warns() {
    let mut bench = Bench::checked();
    let first = bench.device("atlas", Works::READY, Check::Over);
    let second = bench.device("forge", missing("KVM"), Check::Over);
    assert!(bench.tags(first) && !bench.state().needs_setup);
    bench.tick(first, false);
    assert_eq!(bench.chosen(), [second]);
    assert!(!bench.tags(first));
    assert_eq!(bench.state().is_on(first), &ExtensionOn::NotChosen);
    assert_eq!(bench.state().works_nowhere.as_deref(), Some("KVM"));
    bench.tick(first, true);
    assert!(!bench.state().needs_setup, "one of all of them works");
    bench.runs_on(DeviceScope::only([first, second]));
    let state = bench.state();
    assert!(state.works_nowhere.is_none() && state.needs_setup, "picked");
    bench.tick(first, false);
    bench.tick(second, false);
    let state = bench.state();
    assert!(bench.chosen().is_empty() && !state.needs_setup);
    assert_eq!(state.runs_on, Some(DeviceScope::only([])));
}

#[test]
fn an_older_workers_own_tag_goes_too() {
    let mut bench = Bench::checked();
    let id = bench.device("atlas", Works::READY, Check::Over);
    let info = bench.index.workers.get_mut(&id).unwrap();
    info.extensions.checked = None;
    info.tags.insert("phone:ready".to_owned());
    assert!(bench.tags(id));
    let state = bench.state();
    assert_eq!(
        state.is_on(id),
        &ExtensionOn::READY,
        "its tag is all it says"
    );
    bench.tick(id, false);
    assert!(!bench.tags(id));
}

#[test]
fn a_menu_left_open_undoes_nobodys_choice() {
    let mut bench = Bench::checked();
    let [first, second] = ["atlas", "forge"].map(|it| bench.device(it, Works::READY, Check::Over));
    let left_open = bench.change(DeviceScope::only([first]));
    bench.tick(second, false);
    let refused = left_open.apply(&mut bench.index.state, 1).unwrap_err();
    assert_eq!(refused.to_string(), "where it runs was just changed");
    assert_eq!(bench.chosen(), [first]);
    bench.runs_on(DeviceScope::EVERY);
    bench.set(&left_open);
    bench.set(&left_open);
    assert_eq!(bench.chosen(), [first], "asked again after no answer");
}

#[test]
fn a_device_that_an_older_gateway_removed_stops_no_choice() {
    let mut bench = Bench::checked();
    let [first, second] = ["atlas", "forge"].map(|it| bench.device(it, Works::READY, Check::Over));
    let gone = DeviceId::made_at(9);
    let runs_on = &mut bench.index.state.runs_on;
    runs_on.insert(PHONE.to_owned(), DeviceScope::only([first, gone]));
    bench.tick(second, true);
    assert_eq!(
        bench.index.state.runs_on(PHONE),
        &DeviceScope::only([first, second])
    );
    let never_there = bench.change(DeviceScope::only([gone]));
    let refused = never_there.apply(&mut bench.index.state, 1);
    assert_eq!(
        refused,
        Err(crate::shared::setting::CantSet::Gone("device"))
    );
}

#[test]
fn a_device_thats_away_never_warns() {
    let mut bench = Bench::checked();
    let id = bench.device("atlas", missing("KVM"), Check::Over);
    bench.runs_on(DeviceScope::only([id]));
    assert!(bench.state().needs_setup);
    bench.index.workers.get_mut(&id).unwrap().online = false;
    let state = bench.state();
    assert!(!state.needs_setup && state.works_nowhere.is_none());
    assert_eq!(state.is_on(id).lacks(), Some("KVM"));
}

#[test]
fn nothing_is_kept_of_a_check_where_its_not_chosen() {
    let mut bench = Bench::checked();
    let id = bench.device("atlas", Works::READY, Check::Over);
    let mut info = bench.index.workers[&id].clone();
    info.tags.insert("phone:ready".to_owned());
    let before = info.clone();
    placement::forget_where_its_not_chosen(&bench.index.state, id, &mut info);
    assert_eq!(info, before);
    bench.tick(id, false);
    placement::forget_where_its_not_chosen(&bench.index.state, id, &mut info);
    let there = &info.extensions.checked.as_ref().unwrap()[PHONE];
    assert_eq!(there, &ExtensionThere::default());
    assert!(info.tags.is_empty());
}

#[test]
fn a_tag_covers_who_gets_it_later() {
    let mut bench = Bench::checked();
    let first = bench.device("atlas", Works::READY, Check::Over);
    let second = bench.device("forge", Works::READY, Check::Over);
    let tag = "gpu".to_owned();
    bench.runs_on(DeviceScope::tagged(tag.clone()));
    assert!(bench.chosen().is_empty());
    let own = &mut bench.index.workers.get_mut(&first).unwrap().tags;
    own.insert(tag.clone());
    assert_eq!(bench.chosen(), [first], "what it says of itself counts");
    let its = &mut bench.index.state.devices.get_mut(&second).unwrap().tags;
    its.insert(tag);
    assert_eq!(bench.chosen(), [first, second]);
    bench.tick(first, false);
    assert_eq!(bench.chosen(), [second]);
    let refused = |runs_on: DeviceScope| {
        let change = bench.change(runs_on);
        change.apply(&mut bench.index.state.clone(), 1).is_err()
    };
    let tag = "toy:ready".to_owned();
    assert!(refused(DeviceScope::tagged(tag)));
}

#[test]
fn only_a_mac_gets_what_needs_one() {
    let mut bench = Bench::new(json!({"api": 11, "server": {"platform": "mac"}}));
    let mac = bench.device("mac", Works::Unknown, Check::Over);
    let other = bench.device("atlas", Works::Unknown, Check::Over);
    let state = bench.state();
    assert_eq!(state.is_on(mac), &ExtensionOn::READY, "it has no check");
    let why = "Needs a Mac".to_owned();
    assert_eq!(state.is_on(other), &ExtensionOn::CantRun { why });
    assert_eq!(bench.chosen(), [mac]);
}

#[test]
fn a_choice_goes_with_its_device_and_its_extension() {
    let mut bench = Bench::checked();
    let [old, new] = ["old", "new"].map(|name| bench.device(name, Works::READY, Check::Over));
    bench.runs_on(DeviceScope::only([old]));
    assert_eq!(bench.chosen(), [old]);
    bench.set(&ReplaceDevice { device: new, old });
    assert_eq!(bench.chosen(), [new]);
    bench.runs_on(DeviceScope::EVERY);
    bench.tick(new, false);
    bench.index.state.remove_device(new);
    let runs_on = &bench.index.state.runs_on;
    assert!(runs_on.is_empty(), "nothing is left to say: {runs_on:?}");
    bench.runs_on(DeviceScope::tagged("gpu".to_owned()));
    let extension = PHONE.to_owned();
    bench.set(&Change::RemoveExtension { extension });
    assert!(bench.index.state.runs_on.is_empty());
}

#[test]
fn whoever_sets_up_a_device_is_shown_until_its_ready() {
    let mut bench = Bench::checked();
    let [atlas, forge] =
        ["atlas", "forge"].map(|name| bench.device(name, missing("Xcode"), Check::Over));
    let sets_up = SetupNote {
        extension: PHONE.to_owned(),
        installation: None,
        devices: [atlas, forge].into(),
    };
    let [older, newer, below] = [1, 2, 3].map(ThreadId::made_at);
    let listed = |thread, is| {
        let mut summary = meh_testing::thread_summary("Set it up", ProfileId::made_at(1), 1);
        summary.parent = (thread == below).then_some(newer);
        if thread != below {
            summary.notes = sets_up.notes();
        }
        let on = if thread == below { forge } else { atlas };
        let mut listed = Listed::new(on, ProjectId::made_at(1), summary);
        listed.status.is = is;
        let listed = Box::new(listed);
        News::Thread { thread, listed }
    };
    let shown = |bench: &Bench, device| bench.state().on[&device].setting_up;
    let by = |thread, is| Some(SettingUp { thread, is });
    let tell = |bench: &mut Bench, news: News| {
        assert!(super::super::could_change(&bench.index, &news));
        bench.index.apply(news);
    };
    tell(&mut bench, listed(older, thread::State::Working));
    assert_eq!(shown(&bench, atlas), by(older, SetupIs::Working));
    assert_eq!(shown(&bench, forge), by(older, SetupIs::Working));

    tell(&mut bench, listed(newer, thread::State::Unread));
    assert_eq!(shown(&bench, atlas), by(older, SetupIs::Working));
    tell(&mut bench, listed(older, thread::State::Unread));
    assert_eq!(shown(&bench, atlas), by(newer, SetupIs::Stopped));

    tell(&mut bench, listed(below, thread::State::NeedsYou));
    assert_eq!(shown(&bench, forge), by(below, SetupIs::NeedsYou));
    let other = by(newer, SetupIs::Stopped);
    assert_eq!(shown(&bench, atlas), other, "that one is for forge only");

    let info = bench.index.workers.get_mut(&forge).unwrap();
    let there = info.extensions.checked.as_mut().unwrap();
    there.get_mut(PHONE).unwrap().works = Works::READY;
    assert_eq!(shown(&bench, forge), None);
}

#[test]
fn what_the_other_version_says_is_read() {
    let read = |said: serde_json::Value| serde_json::from_value::<OnDevice>(said).unwrap();
    let lacks = read(json!({"is": "lacks", "what": "Xcode"}));
    assert_eq!(
        (lacks.is.lacks(), lacks.check),
        (Some("Xcode"), Check::Over)
    );
    assert_eq!(read(json!({"is": "elsewhere"})).is, ExtensionOn::Unknown);
    let older: ExtensionState = serde_json::from_value(json!({"on": {}})).unwrap();
    assert_eq!(older.runs_on, None, "an older gateway has no choice");
    let there: ExtensionThere =
        serde_json::from_value(json!({"works": {"type": "missing", "what": "x", "setup": "y"}}))
            .unwrap();
    let Works::Missing { fix, .. } = there.works else {
        panic!("{there:?}");
    };
    assert_eq!(fix.setup.as_deref(), Some("y"));
}
