use super::*;
use meh_link::{
    api::{
        DerivedStates, Listed, WorkerInfo,
        connectors::{ConnectorState, Trouble},
        extensions::DeviceScope,
        updates::{Stage, UpdateCommand, UpdateProgress},
    },
    hardware::{self, Hardware},
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{AUTO_FIX, Connector, Device, GITHUB, McpServer, Profile, Project},
};
use meh_proto::{
    extension::{API, GitSource, Package},
    id::{ConnectorId, DeviceId, KeyId, ProfileId, ProjectId, ThreadId},
    profile::Account,
};
use serde_json::json;
use std::collections::BTreeSet;

fn offer(id: &str, ours: &Value) -> Offer {
    let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
    let package = Package::new(manifest.to_string(), "");
    Offer {
        id: id.to_owned(),
        mark: "2".to_owned(),
        kept: InstalledExtension::without_files(&package),
        package,
        source: None,
    }
}

fn running(offer: Offer) -> Offer {
    let mut package = offer.package;
    let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
    let servers = servers.to_string().into();
    package.files.insert("mcp.json".to_owned(), servers);
    Offer {
        kept: InstalledExtension::without_files(&package),
        package,
        ..offer
    }
}

fn view_model(index: &Index, offers: Vec<(Offer, Yours)>) -> ExtensionViewModel {
    ExtensionViewModel::with_offers(index.all_shown_of_extensions(), offers, vec![], true)
}

fn keeps(index: &mut Index, id: &str, kept: InstalledExtension) {
    index.state.extensions.insert(id.to_owned(), kept);
}

fn names(list: &ExtensionsView, title: &str) -> Vec<String> {
    let mut all = list.sections.iter();
    let its = all.find(|section| section.title == title);
    let rows = its.map_or(&[][..], |its| &its.rows).iter();
    rows.map(|row| row.name.clone()).collect()
}

#[test]
fn each_one_from_meh_is_listed_with_its_like() {
    let mut listed = BTreeSet::new();
    for (kind, all) in [
        (
            ExtensionKind::Agent,
            &["antigravity", "claude", "codex", "copilot", "grok", "pi"][..],
        ),
        (
            ExtensionKind::Provider,
            &["opencode-go", "openrouter", "vercel"],
        ),
        (
            ExtensionKind::Service,
            &["dibs", "github", "meh-public-artifacts", "sentry"],
        ),
        (
            ExtensionKind::Tool,
            &["android-emulator", "blender", "browser", "ios-simulator"],
        ),
        (ExtensionKind::Panel, &["changes", "files", "graph"]),
    ] {
        for name in all {
            let ours = ours_in(meh_bundle::manifest(name)).unwrap();
            assert_eq!(ExtensionKind::from_manifest(&ours), kind, "{name}");
            listed.insert(*name);
        }
    }
    assert_eq!(listed, meh_bundle::names().collect());
}

#[test]
fn whats_to_add_is_what_you_dont_have_by_name() {
    let named = |id: &str, name: &str, yours| (offer(id, &json!({"api": 11, "name": name})), yours);
    let offers = vec![
        named("own:web", "web", Yours::Nothing),
        named("files", "Files", Yours::Nothing),
        named("own:toy", "Toy", Yours::Current),
        named("codex", "Codex", Yours::Nothing),
    ];
    let listed = view_model(&Index::default(), offers).list();
    assert_eq!(names(&listed, "Available"), ["Codex", "Files", "web"]);
}

#[test]
fn an_update_is_shown_until_you_have_it_and_if_it_can_be_said_what_it_wants() {
    let older = Yours::Older { wants_more: true };
    let shows = |scopes: Value, api: u32, yours| {
        let mut index = Index::default();
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        keeps(&mut index, "own:toy", kept);
        let offer = offer("own:toy", &json!({"api": api, "scopes": scopes}));
        let list = view_model(&index, vec![(offer, yours)]).list();
        assert!(names(&list, "Available").is_empty());
        list.row("own:toy").unwrap().update == Some(Update::Ready)
    };
    assert!(shows(json!({"say": true}), 11, older));
    assert!(shows(json!({}), 11, older));
    assert!(!shows(json!({}), 99, older));
    assert!(!shows(json!({"microphone": true}), 11, older));
    assert!(!shows(json!({}), 11, Yours::Own));
    assert!(!shows(json!({}), 11, Yours::Current));
}

#[test]
fn updating_all_asks_once_for_those_that_want_more() {
    let mut index = Index::default();
    let ids = ["own:one", "own:two", "own:three", "own:four"];
    for id in ids {
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        keeps(&mut index, id, kept);
    }
    let update = |id: &str, wants_more| {
        let name = id.trim_start_matches("own:");
        let ours = json!({"api": 11, "name": name, "scopes": {"say": wants_more}});
        (offer(id, &ours), Yours::Older { wants_more })
    };
    let all = |of: &[(&str, bool)]| {
        let offers = of.iter().map(|(id, more)| update(id, *more)).collect();
        view_model(&index, offers).list().update_all
    };
    let takes = |button: &Button| {
        let all = button.does.adds().iter();
        all.map(|its| its.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(all(&[("own:one", true)]), None, "it has its own button");
    let its = all(&[
        ("own:one", false),
        ("own:two", true),
        ("own:three", false),
        ("own:four", true),
    ]);
    let UpdateAll { now, asks } = its.unwrap();
    let now: Vec<_> = now.iter().map(|its| &*its.name).collect();
    assert_eq!(now, ["one", "three"]);
    let asks = asks.unwrap();
    assert_eq!(takes(&asks), ["two", "four"]);
    let question = asks.asks.unwrap();
    assert_eq!(question.title, "Update two and four?");
    assert_eq!(question.text, "Their permissions have changed.");
    let named: Vec<_> = question.extensions.iter().map(|its| &*its.name).collect();
    assert_eq!(named, ["two", "four"]);
    assert_eq!(
        all(&[("own:one", false), ("own:two", false)]).unwrap().asks,
        None
    );
}

#[test]
fn whats_recommended_is_in_the_gateways_order_and_can_run_somewhere() {
    let ids = ["own:web", "own:mac", "own:phone", "own:gone"];
    let of = |id: &str, needs: Option<&str>| {
        let ours = json!({"api": 11, "server": {"platform": needs}});
        (running(offer(id, &ours)), Yours::Nothing)
    };
    let starts = |index: &Index| {
        let only_drawn = (offer("own:graph", &json!({"api": 11})), Yours::Nothing);
        let offers = vec![
            only_drawn,
            of("own:phone", None),
            of("own:mac", Some("mac")),
            of("own:web", None),
        ];
        let recommended = ids.map(str::to_owned).into();
        ExtensionViewModel::with_offers(index.all_shown_of_extensions(), offers, recommended, true)
            .list()
            .to_start_with
    };
    let all = |index: &Index| {
        let rows = starts(index).rows.into_iter();
        rows.map(|row| row.id).collect::<Vec<_>>()
    };
    let mut index = Index::default();
    assert_eq!(all(&index), ["own:web", "own:phone"]);
    let mac = WorkerInfo {
        system: "macos".to_owned(),
        ..WorkerInfo::default()
    };
    index.workers.insert(DeviceId::made_at(1), mac);
    assert_eq!(all(&index), ["own:web", "own:mac", "own:phone"]);
    let its = starts(&index);
    let adds = |row: &ExtensionRow| {
        row.button
            .as_ref()
            .map(|it| (it.does.adds().len(), it.asks.clone()))
    };
    assert!(its.rows.iter().all(|row| adds(row) == Some((1, None))));

    let kept = InstalledExtension::without_files(&of("own:phone", None).0.package);
    keeps(&mut index, "own:phone", kept);
    let rows = starts(&index).rows;
    assert_eq!(rows[2].id, "own:phone", "it stays where it was");
    assert!(rows[2].button.as_ref().is_none_or(Button::sets_up));
}

#[test]
fn it_names_what_isnt_sandboxed() {
    let offered = |name: &str, runs_on: Option<&str>| {
        let ours = json!({"api": 11, "name": name, "server": {"runs_on": runs_on}});
        OfferEntry::new(offer("own:toy", &ours), Yours::Nothing)
    };
    let (browser, phone) = (offered("Browser", None), offered("Phone", Some("host")));
    let tablet = offered("Tablet", Some("host"));
    assert_eq!(
        onboarding_permissions_note(&[&browser]),
        "It runs a program on your devices."
    );
    assert_eq!(
        onboarding_permissions_note(&[&browser, &phone, &tablet]),
        "Each runs a program on your devices. Apps in Phone and Tablet aren't sandboxed."
    );
    assert_eq!(
        onboarding_permissions_note(&[&phone]),
        "It runs a program on your devices. Apps in Phone aren't sandboxed."
    );
}

#[test]
fn one_that_doesnt_work_is_still_known_by_its_name_and_says_what_it_needs() {
    let toy = |name: &str, api: u32, scopes: Value| {
        let panel = json!({"name": name, "icon": "box"});
        offer(
            "own:toy",
            &json!({"api": api, "panel": panel, "scopes": scopes}),
        )
        .package
    };
    let asks_sentry = json!({"ask": ["mcp.sentry.dev"]});
    for (id, package, name, compatibility) in [
        (
            "own:bad",
            Package::new("{", ""),
            "bad",
            Compatibility::Invalid,
        ),
        (
            "own:errors",
            toy("Sentry", 11, asks_sentry),
            "Sentry",
            Compatibility::Invalid,
        ),
        (
            "own:toy",
            toy("Toy", 11, json!({})),
            "Toy",
            Compatibility::Compatible,
        ),
        (
            "own:newer",
            toy("Newer", API + 1, json!({})),
            "Newer",
            Compatibility::NeedsNewerMeh,
        ),
    ] {
        let summary = ExtensionSummary::from_kept(id, &InstalledExtension::without_files(&package));
        assert_eq!(
            (&*summary.name, summary.compatibility),
            (name, compatibility),
            "{id}"
        );
    }
}

#[test]
fn githubs_page_offers_auto_fix_and_others_offer_nothing() {
    let index = busy();
    let model = view_model(&index, vec![]);
    let options = |id: &str| model.page(id.parse().unwrap()).unwrap().options;
    let its: Vec<_> = options(GITHUB).into_iter().map(|its| its.option).collect();
    assert_eq!(its, [AUTO_FIX]);
    assert_eq!(options("sentry"), []);
}

type Named<'a> = (&'a str, &'a dyn Fn(&mut Index));

fn busy() -> Index {
    let mut index = Index::default();
    for at in [2, 3] {
        let id = DeviceId::made_at(at);
        let key = DeviceKey::generate().public();
        let device = Device::new(format!("gpu-{at}"), DeviceKind::Computer, key);
        index.state.devices.insert(id, device);
        let mut worker = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        worker.extensions.own_commands.insert("gh".to_owned());
        worker.extensions.own_commands.insert("sentry".to_owned());
        index.workers.insert(id, worker);
    }
    for (at, name) in [(10, "api"), (11, "web")] {
        let project = Project {
            name: name.to_owned(),
            ..Project::default()
        };
        index.state.projects.insert(ProjectId::made_at(at), project);
    }
    let connector = ConnectorId::made_at(20);
    index.state.connectors.insert(
        connector,
        Connector {
            name: "Tracker".to_owned(),
            server: McpServer::Http {
                url: "https://tracker.example.com/mcp".to_owned(),
                secrets: Default::default(),
                sign_in: false,
            },
            used_in: Default::default(),
        },
    );
    for name in meh_bundle::names() {
        let kept = InstalledExtension::without_files(&meh_bundle::package(name));
        keeps(&mut index, name, kept);
    }
    let agents: Vec<_> = index.state.agents().collect();
    let key = KeyId::made_at(1);
    let bought = Account::at_provider("openrouter", key, "sk-or-v1-4f2a");
    let pays = |harness: Harness| [Account::on_device(harness.slug()), bought.clone()];
    let all = agents.iter().flat_map(|of| pays(*of).map(|its| (*of, its)));
    let profiles: Vec<_> = (100..).map(ProfileId::made_at).zip(all).collect();
    for (at, (id, (harness, account))) in profiles.iter().enumerate() {
        let its = Profile {
            name: harness.name().to_owned(),
            harness: *harness,
            account: account.clone(),
            group: None,
        };
        index.state.profiles.insert(*id, its);
        let thread = ThreadId::made_at(200 + at as u64);
        let summary = meh_testing::thread_summary("Work", *id, 0);
        let mut listed = Listed::new(DeviceId::made_at(2), ProjectId::made_at(10), summary);
        listed.status.is_running = true;
        index.threads.insert(thread, listed);
    }
    let projects: Vec<_> = index.state.projects.clone().into_iter().collect();
    let used_in = &mut index.state.connectors.get_mut(&connector).unwrap().used_in;
    used_in.turn_every(false);
    for (id, its) in projects.iter().take(2) {
        used_in.turn_project(*id, its, true);
    }
    let trouble = Trouble {
        what: "It doesn't answer".to_owned(),
        ..Trouble::default()
    };
    for id in [GITHUB, "sentry"] {
        let its = ConnectorState {
            also: vec![connector],
            trouble: vec![trouble.clone()],
            ..ConnectorState::default()
        };
        index.services.insert(id.to_owned(), its);
    }
    index
}

fn offered(index: &Index) -> Vec<(Offer, Yours)> {
    let all = meh_bundle::names().zip([true, false].into_iter().cycle());
    let all = all.map(|(name, wants_more)| {
        let offer = Offer::of(meh_bundle::package(name)).unwrap();
        let yours = match index.state.has_on(name) {
            true => Yours::Older { wants_more },
            false => Yours::Nothing,
        };
        (offer, yours)
    });
    all.collect()
}

fn says_the_same_from_its_part(what: &str, index: &Index) {
    let shows = |part: Index| {
        let recommended = meh_bundle::names().map(str::to_owned).collect();
        ExtensionViewModel::with_offers(part, offered(index), recommended, true)
    };
    let whole = shows(index.clone());
    let part = shows(index.all_shown_of_extensions());
    assert_eq!(part.list(), whole.list(), "{what}: the list");
    for name in meh_bundle::names() {
        let id = name.parse().unwrap();
        let part = shows(index.all_shown_of_extension(name));
        assert_eq!(part.page(id), whole.page(id), "{what}: {name}");
    }
}

#[test]
fn every_answer_is_the_same_from_its_part_as_from_the_whole_index() {
    let index = busy();
    let removal = |index: &Index| {
        let page = ExtensionViewModel::with_offers(index.clone(), vec![], vec![], true)
            .page("claude".parse().unwrap());
        let asks = page.unwrap().buttons.pop().unwrap().asks;
        asks.unwrap().text
    };
    assert!(removal(&index).contains("2 working threads will stop"));
    let changes: [Named; 10] = [
        ("busy", &|_| {}),
        ("a provider removed", &|index| {
            index.state.extensions_off.insert("openrouter".to_owned());
            assert!(removal(index).contains("1 working thread will stop"));
        }),
        ("an agent and a service removed", &|index| {
            let off = ["claude", GITHUB].map(str::to_owned);
            index.state.extensions_off.extend(off);
        }),
        ("still looking for its GPU", &|index| {
            for its in index.workers.values_mut() {
                its.hardware = Some(Hardware {
                    still_looking: true,
                    ..Hardware::default()
                });
            }
            for name in meh_bundle::names() {
                let mut without = DeviceScope::EVERY;
                without.turn_tag(hardware::TAG, false);
                index.state.runs_on.insert(name.to_owned(), without);
            }
        }),
        ("one device each", &|index| {
            let device = *index.workers.keys().next().unwrap();
            for name in meh_bundle::names() {
                let only = DeviceScope::only([device]);
                index.state.runs_on.insert(name.to_owned(), only);
            }
        }),
        ("all away", &|index| {
            index
                .workers
                .values_mut()
                .for_each(|its| its.online = false);
        }),
        ("a phone in a group", &|index| {
            let key = DeviceKey::generate().public();
            let mut phone = Device::new("phone".to_owned(), DeviceKind::App, key);
            phone.group = Some("Work".to_owned());
            let id = DeviceId::made_at(1);
            index.state.devices.insert(id, phone);
        }),
        ("a computer that hasn't said anything", &|index| {
            let key = DeviceKey::generate().public();
            let new = Device::new("new".to_owned(), DeviceKind::Computer, key);
            index.state.devices.insert(DeviceId::made_at(1), new);
        }),
        ("commands to update", &|index| {
            let newer = ["gh", "sentry"].map(|its| (its.to_owned(), "9.9.9".to_owned()));
            index.newest_commands = newer.into();
        }),
        ("updated", &|index| {
            index.underway = meh_bundle::names()
                .map(|name| UpdateProgress {
                    of: UpdateTarget::Extension {
                        extension: name.to_owned(),
                    },
                    is: Stage::Done,
                    version: None,
                    installs: false,
                })
                .collect();
        }),
    ];
    for (what, change) in changes {
        let mut index = index.clone();
        change(&mut index);
        index.state = index.state.with_facts();
        index.states = Some(DerivedStates::said_by_the_gateway(&index, 1));
        says_the_same_from_its_part(what, &index);
    }
}

#[test]
fn a_newer_command_is_offered_where_it_comes_from() {
    let mut index = busy();
    let says = |index: &Index, can_manage: bool| {
        let model = ExtensionViewModel::with_offers(index.clone(), vec![], vec![], can_manage);
        let list = model.list();
        let mut rows = list.sections.iter().flat_map(|its| &its.rows);
        let has_one = rows.any(|row| row.update.is_some());
        let page = model.page("sentry".parse().unwrap()).unwrap();
        let mut gets = page.gets.into_iter();
        let its = gets.find(|its| its.line.words.contains("sentry command"));
        let its = its.unwrap();
        (has_one, its.says, its.button.map(|button| button.does))
    };
    let (has_one, _, button) = says(&index, true);
    assert_eq!((has_one, button), (false, None));
    let command = "sentry".to_owned();
    let versions = &mut index.newest_commands;
    versions.insert(command.clone(), "4.11.0".to_owned());
    let is_out = "4.11.0 is available".to_owned();
    let updates = ExtensionAction::UpdatesCommand(UpdateCommand { command });
    assert_eq!(says(&index, true), (true, is_out.clone(), Some(updates)));
    assert_eq!(says(&index, false), (true, is_out, None));
}

#[test]
fn removing_a_repository_names_its_extensions_and_accounts_for_its_skills() {
    let mut index = Index::default();
    for name in ["Box", "Toy"] {
        let id = format!("own:{}", name.to_lowercase());
        let mut kept = offer(&id, &json!({"api": 11, "name": name})).kept;
        kept.source = Some(GitSource {
            id: 7,
            repository: "Acme/tools".into(),
            commit: "1234567".into(),
            folder: name.into(),
        });
        keeps(&mut index, &id, kept);
    }
    let mut model = view_model(&index, vec![]);
    model.skills.insert("acme/tools".into(), 2);
    let row = model.repository_items().remove(0);
    let asks = row.remove.unwrap().asks.unwrap();
    assert!(
        asks.text
            .starts_with("This also removes Box, Toy and the repository's skills"),
        "{}",
        asks.text
    );
    model.can_manage = false;
    let list = model.list();
    assert!(!list.can_add_repository);
    assert!(list.repositories[0].remove.is_none());
}
