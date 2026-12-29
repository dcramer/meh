use super::*;
use crate::{
    api::{
        News,
        connectors::{ConnectorState, WayIn},
        extensions::DeviceScope,
        updates::{Stage, UpdateProgress},
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Profile, ProjectScope, SignedIn},
    system_load::SystemLoad,
};
use meh_proto::{
    extension::{ExtensionId, InstalledExtension, Package},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use serde_json::json;
use std::collections::BTreeSet;

const NOW: u64 = 1;
const TOY: &str = "own:toy";
const ACME: &str = "own:acme";

type Named<'a> = (&'a str, &'a dyn Fn(&mut Index));

fn kept(ours: serde_json::Value) -> InstalledExtension {
    let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
    InstalledExtension::without_files(&Package::new(manifest.to_string(), ""))
}

fn only_in_chats() -> ProjectScope {
    let mut its = ProjectScope::default();
    its.projects = false;
    its
}

fn device(index: &mut Index, at: u64, system: &str) -> DeviceId {
    let id = DeviceId::made_at(at);
    let key = DeviceKey::generate().public();
    let device = Device::new(format!("d{at}"), DeviceKind::Computer, key);
    index.state.devices.insert(id, device);
    let info = WorkerInfo {
        online: true,
        system: system.to_owned(),
        ..WorkerInfo::default()
    };
    index.workers.insert(id, info);
    id
}

fn thread(index: &mut Index, profile: ProfileId, device: DeviceId) -> ThreadId {
    let summary = meh_testing::thread_summary("Fix it", profile, 1);
    let id = ThreadId::made_at(1);
    let listed = Listed::new(device, ProjectId::made_at(1), summary);
    index.threads.insert(id, listed);
    id
}

fn gateway() -> Index {
    let mut index = Index::default();
    let panel = json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}});
    let account = json!({
        "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
        "client": "c1", "hosts": {"acme.dev": "Bearer"},
    });
    let extensions = &mut index.state.extensions;
    extensions.insert(TOY.to_owned(), kept(panel));
    extensions.insert(
        ACME.to_owned(),
        kept(json!({"api": 11, "account": account})),
    );
    device(&mut index, 1, "linux");
    index.state = std::mem::take(&mut index.state).with_facts();
    index.states = Some(DerivedStates::said_by_the_gateway(&index, NOW));
    index
}

fn marked_anew(before: &Index, change: impl FnOnce(&mut Index)) -> BTreeSet<String> {
    let mut after = before.clone();
    change(&mut after);
    let marks = |index: &Index| DerivedStates::said_by_the_gateway(index, NOW).extensions;
    let was = marks(before);
    let now = marks(&after).into_iter();
    let anew = now.filter(|(id, its)| was.get(id).is_none_or(|was| was.mark != its.mark));
    anew.map(|(id, _)| id).collect()
}

#[test]
fn what_one_extension_is_marks_only_that_one() {
    let index = gateway();
    let acme: ExtensionId = ACME.parse().unwrap();
    let only = |id: &str| BTreeSet::from([id.to_owned()]);
    let is = |way_in: WayIn| ConnectorState {
        way_in,
        ..ConnectorState::default()
    };
    let signs_in = |index: &mut Index| {
        let its = is(WayIn::Expired { who: None });
        index.services.insert(ACME.to_owned(), its);
    };
    assert_eq!(marked_anew(&index, signs_in), only(ACME));
    let has_account = |index: &mut Index| {
        index.state.accounts.insert(acme, SignedIn::default());
    };
    assert_eq!(marked_anew(&index, has_account), only(ACME));
    let updates = |index: &mut Index| {
        let extension = TOY.to_owned();
        index.underway.push(UpdateProgress {
            of: UpdateTarget::Extension { extension },
            is: Stage::Done,
            version: None,
            installs: false,
        });
    };
    assert_eq!(marked_anew(&index, updates), only(TOY));
    let is_used_in = |index: &mut Index| {
        let used_in = &mut index.state.extensions_used_in;
        used_in.insert(TOY.to_owned(), only_in_chats());
    };
    assert_eq!(marked_anew(&index, is_used_in), only(TOY));
    let is_newer = |index: &mut Index| {
        let kept = index.state.extensions.get_mut(TOY).unwrap();
        kept.mark = "another".to_owned();
    };
    assert_eq!(marked_anew(&index, is_newer), only(TOY));
}

#[test]
fn another_one_with_its_name_marks_it_too() {
    let index = gateway();
    let has_another = |index: &mut Index| {
        let panel = json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}});
        index.state.extensions.insert("toy".to_owned(), kept(panel));
    };
    assert!(marked_anew(&index, has_another).contains(TOY));
}

#[test]
fn a_command_of_several_marks_them_only_with_the_one_that_brings_it() {
    let brings = || {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        kept(json!({"api": 11, "account": {
            "authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "c1", "hosts": {"acme.dev": "Bearer"},
            "commands": {"acme": {"version": "1.2.3", "get": get}},
        }}))
    };
    let all = ["own:a", "own:b", "own:c"];
    let mut index = gateway();
    index.state.extension_facts = None;
    for id in all {
        index.state.extensions.insert(id.to_owned(), brings());
    }
    let of = |id: &str| index.all_shown_of_extension(id).state;
    for id in all {
        assert_eq!(of(id).whose_command("acme"), "own:a".parse().ok());
    }
    let came_later = |id: &'static str| {
        move |index: &mut Index| {
            index.state.extensions.get_mut(id).unwrap().on_since_ms = 5;
        }
    };
    let anew = |all: &[&str]| {
        all.iter()
            .map(|id| (*id).to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(marked_anew(&index, came_later("own:a")), anew(&all));
    assert_eq!(marked_anew(&index, came_later("own:c")), anew(&["own:c"]));
    let has_a_newer_one = |index: &mut Index| {
        let version = "1.2.4".to_owned();
        index.newest_commands.insert("acme".to_owned(), version);
    };
    assert_eq!(marked_anew(&index, has_a_newer_one), anew(&["own:a"]));
}

#[test]
fn what_every_page_and_the_list_could_name_marks_all_of_them() {
    let index = gateway();
    let all: BTreeSet<_> = index.state.extension_ids().cloned().collect();
    let one = *index.workers.keys().next().unwrap();
    let changes: [Named; 6] = [
        ("another device", &|index| {
            device(index, 2, "macos");
        }),
        ("goes offline", &|index| {
            index.workers.get_mut(&one).unwrap().online = false;
        }),
        ("another system", &|index| {
            index.workers.get_mut(&one).unwrap().system = "macos".to_owned();
        }),
        ("another name", &|index| {
            index.state.devices.get_mut(&one).unwrap().name = "atlas".to_owned();
        }),
        ("one turned off", &|index| {
            index.state.extensions_off.insert(TOY.to_owned());
        }),
        ("runs elsewhere", &|index| {
            let tagged = DeviceScope::tagged("gpu".to_owned());
            index.state.runs_on.insert(TOY.to_owned(), tagged);
        }),
    ];
    for (what, change) in changes {
        assert_eq!(marked_anew(&index, change), all, "{what}");
    }
}

#[test]
fn a_first_device_marks_the_list_with_only_the_agents_in_meh() {
    let mut index = Index::default();
    for of in Harness::IN_MEH {
        let kept = InstalledExtension::without_files(&meh_bundle::package(of.slug()));
        index.state.extensions.insert(of.slug().to_owned(), kept);
    }
    index.state = std::mem::take(&mut index.state).with_facts();
    let anew = marked_anew(&index, |index| {
        device(index, 1, "macos");
    });
    assert!(!anew.is_empty());
    let on_linux = {
        let mut index = index.clone();
        device(&mut index, 1, "linux");
        index
    };
    let id = *on_linux.workers.keys().next().unwrap();
    let another = marked_anew(&on_linux, |index| {
        index.workers.get_mut(&id).unwrap().system = "macos".to_owned();
    });
    assert_eq!(another, anew);
}

#[test]
fn what_no_answer_reads_marks_nothing() {
    let mut index = gateway();
    let one = *index.workers.keys().next().unwrap();
    let project = ProjectId::made_at(1);
    index.state.projects.insert(project, Project::default());
    let key = DeviceKey::generate().public();
    let phone = Device::new("phone".to_owned(), DeviceKind::App, key);
    let quiet: [Named; 5] = [
        ("a phone", &|index| {
            let id = DeviceId::made_at(9);
            index.state.devices.insert(id, phone.clone());
        }),
        ("load", &|index| {
            index.loads.insert(one, SystemLoad::default());
        }),
        ("a project's name", &|index| {
            index.state.projects.get_mut(&project).unwrap().name = "calc".to_owned();
        }),
        ("a quota", &|index| {
            index.quotas.insert(ProfileId::made_at(1), vec![]);
        }),
        ("a check another device tells of", &|index| {
            index.workers.get_mut(&one).unwrap().problems = vec!["Disk full".to_owned()];
        }),
    ];
    for (what, change) in quiet {
        assert_eq!(marked_anew(&index, change), BTreeSet::new(), "{what}");
    }
}

#[test]
fn a_projects_name_only_counts_where_it_is_said() {
    let mut index = gateway();
    let (project, connector) = (ProjectId::made_at(1), ConnectorId::made_at(1));
    let other = ProjectId::made_at(2);
    for id in [project, other] {
        index.state.projects.insert(id, Project::default());
    }
    let mut used_in = only_in_chats();
    used_in.turn_project(project, &Project::default(), true);
    let its = Connector {
        name: "Acme".to_owned(),
        server: McpServer::Http {
            url: "https://acme.dev/mcp".to_owned(),
            secrets: BTreeMap::new(),
            sign_in: false,
        },
        used_in,
    };
    index.state.connectors.insert(connector, its);
    let service = ConnectorState {
        also: vec![connector],
        ..ConnectorState::default()
    };
    index.services.insert(ACME.to_owned(), service);
    let renames = |id: ProjectId| {
        marked_anew(&index, |index| {
            index.state.projects.get_mut(&id).unwrap().name = "calc".to_owned();
        })
    };
    assert_eq!(renames(project), [ACME.to_owned()].into());
    assert_eq!(renames(other), BTreeSet::new(), "it's named nowhere");
}

#[test]
fn a_working_thread_only_marks_its_own_agent() {
    let mut index = gateway();
    let (one, profile) = (*index.workers.keys().next().unwrap(), ProfileId::made_at(1));
    let its = Profile {
        name: "Claude".to_owned(),
        harness: Harness::ClaudeCode,
        account: Account::on_device("claude"),
        group: None,
    };
    index.state.profiles.insert(profile, its);
    let kept = InstalledExtension::without_files(&meh_bundle::package("claude"));
    index.state.extension_facts = None;
    index.state.extensions.insert("claude".to_owned(), kept);
    index.state = std::mem::take(&mut index.state).with_facts();
    let id = thread(&mut index, profile, one);
    let works = |index: &mut Index| {
        index.threads.get_mut(&id).unwrap().status.is_running = true;
    };
    assert_eq!(marked_anew(&index, works), ["claude".to_owned()].into());
    works(&mut index);
    let goes_on = |index: &mut Index| {
        let its = index.threads.get_mut(&id).unwrap();
        its.summary.title = "Fix it now".to_owned();
        its.summary.seq = 9;
    };
    assert_eq!(marked_anew(&index, goes_on), BTreeSet::new());
}

#[test]
fn an_app_keeps_the_mark_it_was_told_until_the_gateway_says_another() {
    let mut app = gateway();
    app.state.only_facts();
    let was = app.extension(TOY).mark.clone();
    assert!(!was.is_empty());
    let mut state = app.state.clone();
    state.extensions_off.insert(TOY.to_owned());
    app.expect(state, NOW);
    assert_eq!(app.extension(TOY).mark, was);
    let mark = "another".to_owned();
    app.apply(News::ExtensionIs {
        extension: TOY.to_owned(),
        state: Some(ExtensionState {
            mark: mark.clone(),
            ..ExtensionState::default()
        }),
    });
    assert_eq!(app.extension(TOY).mark, mark);
}

#[test]
fn news_that_no_answer_reads_makes_no_marks() {
    let mut index = gateway();
    let kept = index.state.extensions.get_mut(TOY).unwrap();
    kept.mark = "another".to_owned();
    let device = *index.workers.keys().next().unwrap();
    let load = News::Load {
        worker: device,
        load: SystemLoad::default(),
    };
    assert_eq!(index.states_after(&[load], NOW), []);
    let info = index.workers[&device].clone();
    let says = News::Worker {
        worker: device,
        info: Box::new(info),
    };
    let is_toy =
        |news: &News| matches!(news, News::ExtensionIs { extension, .. } if extension == TOY);
    assert!(index.states_after(&[says], NOW).iter().any(is_toy));
}
