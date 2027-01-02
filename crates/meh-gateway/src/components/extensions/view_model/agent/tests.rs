use super::*;
use meh_link::{
    api::{
        AgentFailure, DerivedStates, Index, News, WorkerInfo,
        agents::{ModelsOf, Offered},
        extensions::view_model::{ExtensionPageView, ExtensionRow},
        updates::{Stage, UpdateProgress},
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    placement,
    shared::Device as Paired,
};
use meh_proto::{
    extension::InstalledExtension,
    id::KeyId,
    profile::{Account, Model},
};
use std::collections::{BTreeMap, BTreeSet};

const PI: &str = "pi";
const NOW: u64 = 1;

struct Group {
    index: Index,
}

fn pi() -> Harness {
    Harness::added(PI).unwrap()
}

fn device(at: u64) -> DeviceId {
    format!("{at:026}").parse().unwrap()
}

fn key(at: u64) -> KeyId {
    format!("{at:026}").parse().unwrap()
}

fn a_model() -> ModelsOf {
    let model = Model {
        id: "glm".to_owned(),
        name: "GLM".to_owned(),
        description: String::new(),
        efforts: vec![],
        default_effort: None,
        is_default: false,
        is_older: false,
    };
    ModelsOf {
        said_by: BTreeSet::new(),
        all: vec![Offered {
            model,
            only_on: None,
        }],
    }
}

impl Group {
    fn new(names: &[&str]) -> Self {
        let mut index = Index::default();
        for id in [PI, "codex", "claude", "openrouter", "opencode-go"] {
            let kept = InstalledExtension::without_files(&meh_bundle::package(id));
            index.state.extensions.insert(id.to_owned(), kept);
        }
        let mut group = Self { index };
        for (at, name) in (1..).zip(names) {
            group.adds(device(at), name);
        }
        group
    }

    fn adds(&mut self, id: DeviceId, name: &str) {
        let key = DeviceKey::generate().public();
        let its = Paired::new(name.to_owned(), DeviceKind::Computer, key);
        self.index.state.devices.insert(id, its);
        let mut info = WorkerInfo {
            online: true,
            system: "linux".to_owned(),
            ..WorkerInfo::default()
        };
        info.agents.knows_wanted = true;
        info.agents.installing = Some(vec![]);
        info.agents.failed_agents = Some(BTreeMap::new());
        self.index.workers.insert(id, info);
    }

    fn at(&mut self, at: u64) -> &mut WorkerInfo {
        self.index.workers.get_mut(&device(at)).unwrap()
    }

    fn is_wanted(&mut self) {
        self.index.state.agents_wanted.insert(PI.to_owned());
    }

    fn fails(&mut self, at: u64, is_given: bool) {
        let failure = AgentFailure {
            why: "couldn't reach npm".to_owned(),
            is_given,
            ..AgentFailure::default()
        };
        let its = &mut self.at(at).agents;
        its.installing = Some(vec![PI.to_owned()]);
        let failed = its.failed_agents.get_or_insert_default();
        failed.insert(PI.to_owned(), failure);
    }

    fn pays(&mut self, at: u64, agent: Harness, name: &str, key: u64) -> ProfileId {
        let id = ProfileId::made_at(at);
        let key = self::key(key);
        let account = Account::at_provider("openrouter", key, "sk-or-one-4f2a");
        self.index.state.keys.entry(key).or_default();
        let profile = Profile {
            name: name.to_owned(),
            harness: agent,
            account,
            group: None,
        };
        self.index.state.profiles.insert(id, profile);
        id
    }

    fn model(&self) -> ExtensionViewModel {
        let index = self.index.all_shown_of_extensions();
        ExtensionViewModel::with_offers(index, vec![], vec![], true)
    }

    fn page_of(&self, id: &str) -> ExtensionPageView {
        self.model().page(id.parse().unwrap()).unwrap()
    }

    fn agent(&self) -> ItsAgent {
        self.page_of(PI).agent.unwrap()
    }

    fn row(&self) -> ExtensionRow {
        self.model().list().row(PI).unwrap().clone()
    }

    fn devices(&self) -> Vec<String> {
        let devices = self.page_of(PI).runs_on.unwrap().devices;
        let its = devices.into_iter().filter(|its| its.runs_there);
        let its = its.map(|its| {
            let button = its.button.map(|button| format!(" ({})", button.label));
            format!(
                "{}: {}{}",
                its.name,
                its.says.words,
                button.unwrap_or_default()
            )
        });
        its.collect()
    }

    fn says(&self) -> Option<String> {
        self.agent().installs.map(|says| says.words)
    }

    fn mark(&self) -> String {
        let states = DerivedStates::said_by_the_gateway(&self.index, NOW);
        states.extensions[PI].mark.clone()
    }
}

#[test]
fn each_device_says_how_far_it_is() {
    let mut group = Group::new(&["atlas", "forge", "gpu", "mac", "nas", "old", "quiet"]);
    group.is_wanted();
    group.at(1).agents.installing = Some(vec![PI.to_owned()]);
    group.at(2).agents.installed = vec![PI.to_owned()];
    group.at(3).online = false;
    group.fails(4, false);
    group.fails(5, true);
    group.at(6).agents.knows_wanted = false;
    let quiet = group.index.state.devices.get_mut(&device(7));
    quiet.unwrap().no_threads = true;
    let all = |old: &str| {
        [
            "atlas: Installing",
            "forge: Ready",
            "gpu: Installs when it's back online",
            "mac: Couldn't reach npm. Retrying (Try again)",
            "nas: Couldn't reach npm",
            old,
        ]
        .map(str::to_owned)
    };
    assert_eq!(group.devices(), all("old: Needs a newer meh"));
    assert_eq!(group.says().unwrap(), "Installing on 1 device");
    group.index.underway.push(UpdateProgress {
        of: UpdateTarget::Device { device: device(6) },
        is: Stage::Checking,
        ..UpdateProgress::default()
    });
    assert_eq!(group.devices(), all("old: Updating meh first"));
    group.index.underway.clear();
    group.fails(6, false);
    let failed = "a retry is only for one that knows it";
    assert_eq!(group.devices(), all("old: Needs a newer meh"), "{failed}");
    group.at(6).agents.failed_agents = Some(BTreeMap::new());
    group.at(6).agents.installing = Some(vec![]);
    let old = group.at(6);
    (old.online, old.update.is_restarting) = (false, true);
    assert_eq!(group.devices(), all("old: Installs when it's back online"));
    group.at(6).online = true;
    group.at(6).agents.knows_wanted = true;
    assert_eq!(group.devices(), all("old: Installing"));
    assert_eq!(group.says().unwrap(), "Installing on 2 devices");
    group.at(2).online = false;
    assert_eq!(group.devices()[1], "forge: Ready", "what it said counts");
}

#[test]
fn its_said_how_many_have_it_once_none_is_at_it() {
    let mut group = Group::new(&["atlas", "forge"]);
    assert_eq!(
        (group.says(), group.row().says),
        (None, None),
        "nobody asked"
    );
    group.is_wanted();
    let row = group.row().says.unwrap();
    assert_eq!(row.words, "Installing on 2 devices");
    assert_eq!(row.tone, Tone::Working);
    group.at(1).agents.installed = vec![PI.to_owned()];
    group.fails(2, false);
    assert_eq!(group.says().unwrap(), "Ready on 1 of 2");
    group.at(2).agents.installed = vec![PI.to_owned()];
    assert_eq!(group.says().unwrap(), "Ready on 2 devices");
    let needs = group.row().says.unwrap();
    assert_eq!((needs.tone, &*needs.words), (Tone::NeedsYou, "Needs a key"));
    group.pays(1, pi(), "Work", 1);
    assert_eq!(group.row().says, None);
    for id in [1, 2] {
        group.index.workers.remove(&device(id));
    }
    assert_eq!(group.says(), None, "it runs nowhere");
}

#[test]
fn its_keys_say_which_step_comes_next() {
    let mut group = Group::new(&["atlas"]);
    let needs = group.agent().needs.unwrap();
    assert_eq!((needs.tone, &*needs.words), (Tone::Note, "Needs a key"));
    group.is_wanted();
    assert_eq!(group.agent().needs.unwrap().tone, Tone::NeedsYou);
    assert_eq!(group.agent().next, NextStep::Waits);

    let codex = group.pays(1, Harness::Codex, "Work", 1);
    group.index.models.insert(codex, a_model());
    let [key] = group.agent().keys[..] else {
        panic!("a key of another agent can be used too");
    };
    assert!(!key.is_on);
    assert_eq!(group.agent().next, NextStep::Waits);
    assert_eq!(group.agent().starts_with, None, "that's Codex's");

    let first = group.pays(2, pi(), "Work", 1);
    let its = group.agent();
    assert_eq!(its.keys.len(), 1, "it's one key");
    assert!(its.keys[0].is_on && its.keys[0].lacks_a_model);
    let key = self::key(1);
    assert_eq!((its.needs, its.next), (None, NextStep::Models { key }));
    assert_eq!(its.starts_with, None);

    let other = group.pays(3, pi(), "Home", 2);
    group.index.models.insert(other, a_model());
    assert_eq!(group.agent().starts_with, None, "no device gets the key");
    group.at(1).agents.keys_lent = [first, other].into();
    let its = group.agent();
    assert_eq!(
        (its.next, its.starts_with),
        (NextStep::Installs, Some(other))
    );
    group.index.models.insert(first, a_model());
    assert_eq!(group.agent().starts_with, Some(other), "by name");
    let home = group.index.state.keys.get_mut(&self::key(2)).unwrap();
    home.off.insert(other);
    assert_eq!(group.agent().starts_with, Some(first));
    group.at(1).online = false;
    assert_eq!(group.agent().starts_with, None);
    group.at(1).agents.profiles.insert(first);
    assert_eq!(group.agent().starts_with, Some(first), "it has it");
    let mut runs_on = group.index.state.runs_on(PI).clone();
    placement::turn_device(&group.index, &mut runs_on, device(1), false);
    group.index.state.runs_on.insert(PI.to_owned(), runs_on);
    assert_eq!(group.agent().starts_with, None, "it's off there");
}

#[test]
fn one_with_other_ways_to_pay_needs_a_profile_and_starts_where_its_signed_in() {
    let mut group = Group::new(&["atlas"]);
    let claude = |group: &Group| group.page_of("claude").agent.unwrap();
    let its = claude(&group);
    assert_eq!(its.pays_with, "profile");
    assert_eq!(its.needs.unwrap().words, "Needs a profile");
    let id = ProfileId::made_at(1);
    let account = Account::Subscription {
        email: None,
        plan: None,
        organization: None,
    };
    let profile = Profile {
        name: "Max".to_owned(),
        harness: Harness::ClaudeCode,
        account,
        group: None,
    };
    group.index.state.profiles.insert(id, profile);
    let its = claude(&group);
    assert_eq!((its.needs, its.next), (None, NextStep::Installs));
    assert_eq!(its.starts_with, None);
    group.at(1).agents.profiles.insert(id);
    assert_eq!(claude(&group).starts_with, Some(id));
    assert_eq!(group.page_of("openrouter").agent, None);
}

#[test]
fn whatever_changes_the_answer_marks_it() {
    let mut group = Group::new(&["atlas", "forge"]);
    let mut before = (group.agent(), group.devices(), group.mark());
    let mut changes = |what: &str, group: &Group| {
        let now = (group.agent(), group.devices(), group.mark());
        assert_ne!((&before.0, &before.1), (&now.0, &now.1), "{what}");
        assert_ne!(before.2, now.2, "{what} isn't marked");
        before = now;
    };
    group.is_wanted();
    changes("it's asked for", &group);
    group.at(1).agents.installed = vec![PI.to_owned()];
    changes("it's there", &group);
    group.fails(2, false);
    changes("it fails", &group);
    group.fails(2, true);
    changes("MEH_AGENTS decides", &group);
    group.at(2).agents.failed_agents = Some(BTreeMap::new());
    changes("it's tried again", &group);
    group.at(2).agents.installing = Some(vec![]);
    group.at(2).agents.knows_wanted = false;
    changes("an older meh", &group);
    group.index.underway.push(UpdateProgress {
        of: UpdateTarget::Device { device: device(2) },
        is: Stage::Going,
        ..UpdateProgress::default()
    });
    changes("that's updated", &group);
    let quiet = group.index.state.devices.get_mut(&device(2));
    quiet.unwrap().no_threads = true;
    changes("it runs no threads", &group);
    let codex = group.pays(1, Harness::Codex, "Work", 1);
    changes("another agent's key, before it has a profile", &group);
    let its = group.pays(2, pi(), "Work", 1);
    changes("its key is on", &group);
    group.index.models.insert(its, a_model());
    changes("a model is on", &group);
    group.at(1).agents.keys_lent.insert(its);
    changes("a device gets its key", &group);
    group.at(1).agents.refused.insert(its);
    changes("the device can't use its key", &group);
    let key = group.index.state.keys.get_mut(&self::key(1)).unwrap();
    key.off.insert(its);
    changes("its key is off", &group);
    group.index.state.profiles.remove(&codex);
    group.index.state.profiles.remove(&its);
    changes("the key went", &group);
}

#[test]
fn models_that_come_later_mark_it_too() {
    let bench = crate::test_harness::Bench::new();
    let key = self::key(1);
    let id = ProfileId::made_at(1);
    let profile = Profile {
        name: "Work".to_owned(),
        harness: pi(),
        account: Account::at_provider("openrouter", key, "sk-or-one-4f2a"),
        group: None,
    };
    let adds = bench.edits(|state| state.add_key(key, vec![(id, profile)]).unwrap());
    adds.unwrap();
    let mark = || bench.gateway.index().extension(PI).mark.clone();
    let before = mark();
    bench.gateway.with(|core| {
        core.view().show(News::Models {
            profile: id,
            models: Some(a_model()),
        });
    });
    assert_ne!(mark(), before);
}

#[test]
fn missing_discovery_agent_shows_not_installed_instead_of_installing() {
    let mut group = Group::new(&[
        "user-box",
        "missing-installable",
        "missing-manual",
        "too-old",
    ]);
    group.is_wanted();
    group.at(1).agents.installed = vec![PI.to_owned()];
    group.at(1).agents.installing = Some(vec![]);

    group.at(2).agents.installing = Some(vec![]);
    group.at(2).agents.missing.insert(
        PI.to_owned(),
        meh_link::api::agents::AgentMissing {
            can_install: true,
            found_version: None,
            from: None,
        },
    );

    group.at(3).agents.installing = Some(vec![]);
    group.at(3).agents.missing.insert(
        PI.to_owned(),
        meh_link::api::agents::AgentMissing {
            can_install: false,
            found_version: None,
            from: Some("https://acme.dev/".into()),
        },
    );

    group.at(4).agents.installing = Some(vec![]);
    group.at(4).agents.missing.insert(
        PI.to_owned(),
        meh_link::api::agents::AgentMissing {
            can_install: true,
            found_version: Some("0.9.0".into()),
            from: None,
        },
    );

    assert_eq!(
        group.devices(),
        [
            "missing-installable: Not installed (Install)",
            "missing-manual: Not installed",
            "too-old: Version 0.9.0 is too old (Install)",
            "user-box: Ready",
        ]
    );

    let mut all_missing = Group::new(&["only-box"]);
    all_missing.is_wanted();
    let profile = all_missing.pays(1, pi(), "Work", 1);
    all_missing.index.models.insert(profile, a_model());
    all_missing.at(1).agents.profiles.insert(profile);
    all_missing.at(1).agents.installing = Some(vec![]);
    all_missing.at(1).agents.missing.insert(
        PI.to_owned(),
        meh_link::api::agents::AgentMissing {
            can_install: true,
            found_version: None,
            from: None,
        },
    );
    assert_eq!(all_missing.says().as_deref(), Some("Not installed"));
    assert_eq!(all_missing.agent().starts_with, None);
}
