use super::*;
use crate::{
    api::{
        connectors::{ChangeConnector, NewConnector, RemoveConnector},
        extensions::{KeepExtension, TurnOption},
        members::{RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        profiles::RemoveProfile,
        projects::RemoveProject,
        settings::{Change, ChangeSettings, Grouped, Named, SetupPart},
    },
    habitat::HabitatKind,
    icons::IconOverride,
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{
        Destination, Device, LegacyScope, MAX_PROMPT_PROJECTS, McpServer, Profile, Project,
        ProjectScope, PromptSource, Setup, SignedIn, Telemetry,
        limits::{LimitChange, TemporaryLimit},
    },
    trust_alert::TrustAlert,
};
use meh_proto::{
    extension::{ExtensionId, InstalledExtension, Package},
    profile::{Account, Harness},
};
use serde_json::json;

const NOW: u64 = 1_000;

struct All {
    state: State,
    device: DeviceId,
    project: ProjectId,
    chats: ChatId,
    profile: ProfileId,
    connector: ConnectorId,
}

fn server(url: &str) -> McpServer {
    McpServer::Http {
        url: url.into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    }
}

impl All {
    fn new() -> Self {
        let mut state = State::default();
        let (device, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
        let key = DeviceKey::generate().public();
        let gpu = Device::new("gpu-01".into(), DeviceKind::Computer, key);
        state.devices.insert(device, gpu);
        let name = "api".to_owned();
        let api = Project {
            name,
            ..Project::default()
        };
        state.projects.insert(project, api);
        let profile = ProfileId::made_at(1);
        let codex = Profile {
            name: "Codex".into(),
            harness: Harness::Codex,
            account: Account::key("sk-1234"),
            group: None,
        };
        state.profiles.insert(profile, codex);
        state.settle(NOW);
        let chats = *state.chats.keys().next().unwrap();
        let mut all = Self {
            state,
            device,
            project,
            chats,
            profile,
            connector: ConnectorId::made_at(1),
        };
        let added = all.adds("Linear");
        all.does(&added);
        all
    }

    fn adds(&self, name: &str) -> NewConnector {
        NewConnector {
            connector: self.connector,
            name: name.into(),
            server: server("https://example.com"),
            used_in: ProjectScope::default(),
        }
    }

    fn does(&mut self, setting: &impl Setting) -> String {
        let words = setting.describe(&self.state);
        self.state.show(setting, NOW).unwrap();
        let once = self.state.clone();
        self.state.show(setting, NOW + 1).unwrap();
        assert_eq!(self.state, once, "a second time does nothing: {words}");
        words
    }

    fn refuses(&mut self, setting: &impl Setting) -> CantSet {
        let mut state = self.state.clone();
        setting.apply(&mut state, NOW).unwrap_err()
    }
}

fn word(word: &str, on: bool) -> Change {
    let word = word.into();
    Change::Word { word, on }
}

fn heard_as(heard: &str, on: bool) -> Change {
    let (word, heard) = ("Cramer".into(), heard.into());
    Change::HeardAs { word, heard, on }
}

#[test]
fn a_word_is_there_once_and_whats_heard_leads_to_one() {
    let mut all = All::new();
    all.does(&word("Cramer", true));
    all.does(&word("Kramer", true));
    all.does(&heard_as("Cremer", true));
    all.does(&heard_as("cremer", true));
    assert_eq!(all.state.words["Cramer"].heard_as, ["Cremer".into()].into());
    let to_the_other = Change::HeardAs {
        word: "Kramer".into(),
        heard: "CREMER".into(),
        on: true,
    };
    for (change, why) in [
        (word("cramer", true), "Cramer is already in the list."),
        (word(" ,. ", true), "Type a name or word."),
        (heard_as("Cramer", true), "Cramer is how it's spelled."),
        (to_the_other, "CREMER is already replaced with Cramer."),
        (
            word(&"a".repeat(61), true),
            "A name or word must be 60 characters or fewer.",
        ),
    ] {
        assert_eq!(all.refuses(&change).to_string(), why);
    }
    all.does(&heard_as("cramer", true));
    all.does(&word("Cramer", false));
    assert_eq!(
        all.refuses(&heard_as("Cremer", true)),
        CantSet::Gone("word")
    );
}

#[test]
fn each_change_says_how_it_should_be_and_what_it_did() {
    let mut all = All::new();
    let (device, project) = (all.device, all.project);
    let work = || Some("Work".to_owned());
    let repository = || "acme/skills".to_owned();
    let extension = || "own:errors".to_owned();
    let tag = |on| Change::DeviceTag {
        device,
        tag: "gpu".into(),
        on,
    };
    let chosen = |choice| Change::ProjectChoice {
        project,
        by: extension(),
        choice,
    };
    let connector = all.connector;
    let mut only_chats = ProjectScope::default();
    only_chats.turn_every(false);
    only_chats.turn_chats(true);
    let part = |part| Change::SetUpWorktrees { project, part };
    for (change, words) in [
        (
            Change::Name {
                of: Named::Device(device),
                name: " big  one ".into(),
            },
            "renamed gpu-01 to big one",
        ),
        (
            Change::Name {
                of: Named::Project(project),
                name: "site".into(),
            },
            "renamed project api to site",
        ),
        (
            Change::Name {
                of: Named::Profile(all.profile),
                name: "Mine".into(),
            },
            "renamed profile Codex to Mine",
        ),
        (
            Change::Name {
                of: Named::Connector(all.connector),
                name: "Board".into(),
            },
            "renamed the connector Linear to Board",
        ),
        (
            Change::UseIn {
                whose: connector.into(),
                from: ProjectScope::default(),
                used_in: only_chats,
            },
            "changed where the connector Board can be used: Chats",
        ),
        (
            Change::UseInProject {
                whose: connector.into(),
                project,
                on: true,
            },
            "turned the connector Board on in the project site",
        ),
        (
            Change::Group {
                of: Grouped::Device(device),
                group: work(),
            },
            "put big one in the group Work",
        ),
        (
            Change::Group {
                of: Grouped::Device(device),
                group: None,
            },
            "took big one out of its group",
        ),
        (tag(true), "tagged big one with gpu"),
        (tag(false), "took the tag gpu off big one"),
        (
            Change::DeviceThreads { device, on: false },
            "stopped threads from running on big one",
        ),
        (
            Change::DeviceTurns {
                device,
                most: Some(8),
            },
            "let big one run 8 agents at once",
        ),
        (
            Change::DeviceTurns { device, most: None },
            "let big one run an automatic number of agents at once",
        ),
        (
            part(SetupPart::Script(Some("npm ci".into()))),
            "changed the setup script of site",
        ),
        (
            part(SetupPart::Cleanup(None)),
            "changed the cleanup script of site",
        ),
        (
            chosen(Some(json!("acme/site"))),
            "chose what the extension errors shows for site",
        ),
        (
            chosen(None),
            "forgot what the extension errors shows for site",
        ),
        (
            Change::TurnExtension {
                extension: extension(),
                on: false,
            },
            "removed the extension errors",
        ),
        (
            Change::TurnExtension {
                extension: extension(),
                on: true,
            },
            "added the extension errors",
        ),
        (
            Change::AddSkills {
                repository: repository(),
                group: None,
            },
            "added the skills of acme/skills",
        ),
        (
            Change::Group {
                of: Grouped::Skills(repository()),
                group: work(),
            },
            "put the skills of acme/skills in the group Work",
        ),
        (
            Change::RemoveSkills {
                repository: repository(),
            },
            "removed the skills of acme/skills",
        ),
        (
            word(" Cramer ", true),
            "added Cramer to the names and words",
        ),
        (
            heard_as("Kramer", true),
            "had speech to text write Cramer instead of Kramer",
        ),
        (
            heard_as("Kramer", false),
            "stopped replacing Kramer with Cramer",
        ),
        (
            word("Cramer", false),
            "removed Cramer from the names and words",
        ),
        (
            Change::Telemetry {
                level: Telemetry::Off,
            },
            "turned telemetry off",
        ),
        (
            Change::Telemetry {
                level: Telemetry::Basic,
            },
            "shared basic telemetry with the meh team",
        ),
        (
            Change::Telemetry {
                level: Telemetry::Diagnostics,
            },
            "shared diagnostics with the meh team",
        ),
        (
            Change::AutomaticUpdates { on: false },
            "turned automatic updates off",
        ),
        (
            Change::Advanced {
                limit: LimitChange::ArchivedDays(None),
                from: None,
            },
            "turned off expiring threads by age",
        ),
        (
            Change::Advanced {
                limit: LimitChange::Temporary(TemporaryLimit::Bytes(100_000_000_000)),
                from: None,
            },
            "limited worktrees and sandboxes to 100 GB on each device",
        ),
        (
            Change::Habitat {
                habitat: HabitatKind::Sandbox,
            },
            "had new threads run in a sandbox",
        ),
        (
            Change::ProjectHabitat {
                project,
                habitat: Some(HabitatKind::Worktree),
            },
            "had new threads of site run in a worktree",
        ),
        (
            Change::ProjectHabitat {
                project,
                habitat: None,
            },
            "had site run threads as other projects do",
        ),
        (
            Change::ProjectIcon {
                project,
                icon: Some(IconOverride {
                    label: Some("si".into()),
                    tint: Some(2),
                    ..IconOverride::default()
                }),
            },
            "changed the icon of site",
        ),
        (
            Change::ProjectIcon {
                project,
                icon: Some(IconOverride {
                    glyph: Some("rocket".into()),
                    ..IconOverride::default()
                }),
            },
            "changed the icon of site",
        ),
        (
            Change::ProjectGlyph {
                project,
                glyph: Some("cat".into()),
            },
            "changed the icon of site",
        ),
        (
            Change::ProjectIcon {
                project,
                icon: None,
            },
            "reset the icon of site",
        ),
        (
            Change::DeviceHabitat {
                device,
                habitat: Some(HabitatKind::Worktree),
            },
            "had new threads on big one run in a worktree",
        ),
        (
            Change::DeviceHabitat {
                device,
                habitat: None,
            },
            "had big one run threads as other devices do",
        ),
    ] {
        assert_eq!(all.does(&change), words);
        let sent = serde_json::to_string(&change).unwrap();
        assert_eq!(serde_json::from_str::<Change>(&sent).unwrap(), change);
    }
    let its = &all.state.devices[&device];
    assert_eq!((its.name.as_str(), &its.group), ("big one", &None));
    assert!(all.state.no_updates && all.state.diagnostics.is_on());
    for bad in [
        IconOverride {
            label: Some("!!".into()),
            ..IconOverride::default()
        },
        IconOverride {
            label: Some("12".into()),
            ..IconOverride::default()
        },
        IconOverride {
            label: Some("ABC".into()),
            ..IconOverride::default()
        },
        IconOverride {
            tint: Some(6),
            ..IconOverride::default()
        },
        IconOverride {
            image: Some(crate::icons::Icon {
                sum: "abc".into(),
                fades_on_dark: false,
                fades_on_light: false,
            }),
            ..IconOverride::default()
        },
        IconOverride {
            glyph: Some("skull".into()),
            ..IconOverride::default()
        },
    ] {
        let change = Change::ProjectIcon {
            project,
            icon: Some(bad),
        };
        all.refuses(&change);
    }
}

#[test]
fn a_glyph_keeps_the_rest_of_the_icon_and_outlives_a_colour_from_an_older_app() {
    let mut all = All::new();
    let project = all.project;
    let icon = |label: Option<&str>, tint, glyph: Option<&str>| IconOverride {
        label: label.map(str::to_owned),
        tint,
        glyph: glyph.map(str::to_owned),
        image: None,
    };
    let sets = |icon| Change::ProjectIcon { project, icon };
    let draws = |glyph: Option<&str>| Change::ProjectGlyph {
        project,
        glyph: glyph.map(str::to_owned),
    };
    let uploaded = Some(IconOverride::from_image(crate::icons::Icon {
        sum: "abc".into(),
        fades_on_dark: false,
        fades_on_light: false,
    }));
    all.state.projects.get_mut(&project).unwrap().icon = uploaded.clone();
    for (change, expected) in [
        (draws(None), uploaded),
        (draws(Some("cat")), Some(icon(None, None, Some("cat")))),
        (
            sets(Some(icon(None, Some(2), None))),
            Some(icon(None, Some(2), Some("cat"))),
        ),
        (
            sets(Some(icon(Some("AB"), Some(2), None))),
            Some(icon(Some("AB"), Some(2), None)),
        ),
        (
            draws(Some("dog-house")),
            Some(icon(Some("AB"), Some(2), None)),
        ),
        (
            draws(Some("bird")),
            Some(icon(Some("AB"), Some(2), Some("bird"))),
        ),
        (
            sets(Some(icon(Some("AB"), Some(2), None))),
            Some(icon(Some("AB"), Some(2), Some("bird"))),
        ),
        (draws(None), Some(icon(Some("AB"), Some(2), None))),
        (sets(None), None),
        (draws(Some("cat")), Some(icon(None, None, Some("cat")))),
        (draws(None), None),
    ] {
        match &change {
            Change::ProjectGlyph {
                glyph: Some(glyph), ..
            } if glyph == "dog-house" => {
                all.refuses(&change);
            }
            _ => {
                all.does(&change);
            }
        }
        assert_eq!(all.state.projects[&project].icon, expected, "{change:?}");
    }
}

#[test]
fn each_other_request_does_the_same_the_second_time() {
    let mut all = All::new();
    let (device, project, connector) = (all.device, all.project, all.connector);
    let concerns = [(TrustAlert::Joined, 1), (TrustAlert::CopiedKey, 2)];
    all.state.devices.get_mut(&device).unwrap().concerns = concerns.into();
    let question = TrustAlert::Joined;
    let settled = SettleQuestion {
        device,
        question,
        since_ms: None,
    };
    assert_eq!(all.does(&settled), "said gpu-01 is theirs");
    let resume = |since_ms| ResumeDevice { device, since_ms };
    assert_eq!(all.does(&SuspendDevice { device }), "blocked gpu-01");
    let suspended = all.state.devices[&device].suspended.unwrap();
    assert_eq!(suspended.why, Some(TrustAlert::CopiedKey));
    assert_eq!(suspended.since_ms, NOW, "not when it was sent again");
    assert_eq!(all.does(&resume(None)), "unblocked gpu-01");

    let again = all.adds("Another");
    all.does(&again);
    assert_eq!(all.state.connectors[&connector].name, "Linear");
    let server = server("https://example.com/new");
    let changed = ChangeConnector { connector, server };
    assert_eq!(all.does(&changed), "changed the connector Linear");
    let removed = RemoveConnector { connector };
    assert_eq!(all.does(&removed), "removed the connector Linear");

    let profile = all.profile;
    all.does(&RemoveProfile { profile });
    all.does(&RemoveProject { project });
    all.does(&RemoveDevice { device });
    let State {
        devices,
        projects,
        profiles,
        connectors,
        chats,
        ..
    } = &all.state;
    assert!(devices.is_empty() && profiles.is_empty() && connectors.is_empty());
    assert!(projects.is_empty());
    assert_eq!(chats.keys().collect::<Vec<_>>(), [&all.chats]);
}

#[test]
fn whats_about_something_thats_gone_says_so() {
    let mut all = All::new();
    let (device, project) = (DeviceId::made_at(9), ProjectId::made_at(9));
    let of = Named::Device(device);
    let name = "x".to_owned();
    let why = all.refuses(&Change::Name { of, name });
    assert_eq!(why, CantSet::Gone("device"));
    assert_eq!(why.to_string(), "that device was removed");
    let of = Grouped::Skills("acme/skills".into());
    let why = all.refuses(&Change::Group { of, group: None });
    assert_eq!(why, CantSet::Gone("repository of skills"));
    let part = SetupPart::Script(None);
    let why = all.refuses(&Change::SetUpWorktrees { project, part });
    assert_eq!(why, CantSet::Gone("project"));
    let why = all.refuses(&SuspendDevice { device });
    assert_eq!(why, CantSet::Gone("device"));
    let changed = ChangeConnector {
        connector: ConnectorId::made_at(9),
        server: server("https://example.com"),
    };
    assert_eq!(all.refuses(&changed), CantSet::Gone("connector"));
}

#[test]
fn where_chats_are_kept_only_a_choice_changes() {
    let mut all = All::new();
    let chat = all.chats;
    let project = chat.as_project();
    let fixed = CantSet::is_for_chats();
    let name = "Mine".to_owned();
    let of = Named::Project(project);
    assert_eq!(all.refuses(&Change::Name { of, name }), fixed);
    let of = Grouped::Project(project);
    assert_eq!(all.refuses(&Change::Group { of, group: None }), fixed);
    let part = SetupPart::Script(None);
    let why = all.refuses(&Change::SetUpWorktrees { project, part });
    assert_eq!(why, fixed);
    assert_eq!(all.refuses(&RemoveProject { project }), fixed);
    let habitat = Change::ProjectHabitat {
        project,
        habitat: None,
    };
    assert_eq!(all.refuses(&habitat), fixed);
    let icon = Change::ProjectIcon {
        project,
        icon: None,
    };
    assert_eq!(all.refuses(&icon), fixed);
    let chose = |choice| Change::ChatChoice {
        chat,
        by: "own:errors".into(),
        choice,
    };
    let words = all.does(&chose(Some(json!(1))));
    assert_eq!(words, "chose what the extension errors shows for Chats");
    assert_eq!(all.state.chats[&chat].choices["own:errors"], json!(1));
    all.does(&chose(None));
    assert!(all.state.chats[&chat].choices.is_empty());
    all.does(&chose(Some(json!(1))));
    all.does(&Change::RemoveExtension {
        extension: "own:errors".into(),
    });
    assert!(all.state.chats[&chat].choices.is_empty());
    let gone = Change::ChatChoice {
        chat: ChatId::made_at(9),
        by: "own:errors".into(),
        choice: Some(json!(1)),
    };
    assert_eq!(all.refuses(&gone), CantSet::Gone("chat"));
}

#[test]
fn whats_too_long_or_one_too_many_is_refused() {
    let mut all = All::new();
    let (device, project) = (all.device, all.project);
    let named = |name: String| {
        let of = Named::Device(device);
        Change::Name { of, name }
    };
    all.does(&named("é".repeat(80)));
    for name in ["é".repeat(81), " \n".into(), String::new()] {
        all.refuses(&named(name));
    }
    for most in [0, 101] {
        let most = Some(most);
        all.refuses(&Change::DeviceTurns { device, most });
    }
    let tag = |tag: String| {
        let on = true;
        Change::DeviceTag { device, tag, on }
    };
    for at in 0..MOST_TAGS_HERE {
        all.does(&tag(format!("tag-{at}")));
    }
    all.refuses(&tag("one-more".into()));
    all.refuses(&Change::ProjectChoice {
        project,
        by: "own:errors".into(),
        choice: Some(json!("x".repeat(2000))),
    });
    let large = KeepExtension {
        extension: "own:large".into(),
        package: Package::new("{}", "c".repeat(Package::LARGEST)),
        source: None,
    };
    all.refuses(&large);
    all.refuses(&Change::AddSkills {
        repository: "../secrets".into(),
        group: None,
    });
    let off = |at: usize| Change::TurnExtension {
        extension: format!("own:{at}"),
        on: false,
    };
    for at in 0..MOST_OF_A_KIND {
        all.state.show(&off(at), NOW).unwrap();
    }
    all.refuses(&off(MOST_OF_A_KIND));
    all.does(&off(0));
    let many = |count| ChangeSettings {
        changes: vec![off(0); count],
    };
    assert!(many(0).check().is_err() && many(51).check().is_err());
    assert!(many(1).check().is_ok() && many(50).check().is_ok());
}

const MOST_TAGS_HERE: usize = 20;

#[test]
fn a_group_is_the_same_however_its_typed() {
    let mut all = All::new();
    let grouped = |of, group: &str| Change::Group {
        of,
        group: Some(group.into()),
    };
    let (device, profile) = (all.device, all.profile);
    all.does(&grouped(Grouped::Device(device), "Work"));
    all.does(&grouped(Grouped::Profile(profile), " work"));
    let its = all.state.profiles[&profile].group.as_deref();
    assert_eq!(its, Some("Work"));
    all.refuses(&grouped(Grouped::Device(device), " "));
    let older = "x".repeat(60);
    all.state.devices.get_mut(&device).unwrap().group = Some(older.clone());
    all.does(&grouped(Grouped::Profile(profile), &older));
}

#[test]
fn an_extension_goes_with_what_was_chosen_for_it_each_time_later_than_before() {
    let mut all = All::new();
    let project = all.project;
    let extension = || "own:errors".to_owned();
    let kept = |code: &str| KeepExtension {
        extension: extension(),
        package: Package::new("{}", code),
        source: None,
    };
    let removed = || Change::RemoveExtension {
        extension: extension(),
    };
    all.does(&removed());
    assert!(all.state.extensions_gone.is_empty(), "it was never there");
    assert_eq!(all.does(&kept("a")), "added the extension errors");
    assert_eq!(all.does(&kept("b")), "changed the extension errors");
    all.does(&Change::ProjectChoice {
        project,
        by: extension(),
        choice: Some(json!(1)),
    });
    assert_eq!(all.does(&removed()), "removed the extension errors");
    assert!(all.state.projects[&project].choices.is_empty());
    let first = all.state.extensions_gone["own:errors"];
    assert_eq!(first.ms, NOW);
    all.does(&kept("a"));
    all.does(&removed());
    assert!(all.state.extensions_gone["own:errors"] > first);
}

#[test]
fn an_option_is_on_only_while_its_extension_has_it_and_is_on() {
    let mut all = All::new();
    let manifest = json!({"extensions": {"tools.meh": {
        "api": 16, "options": {"auto_fix": {"name": "Auto-fix pull requests"}},
    }}});
    let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
    all.state.extensions.insert(GITHUB.to_owned(), kept);
    let turned = |option: &str, on| TurnOption {
        extension: GITHUB.parse().unwrap(),
        option: option.to_owned(),
        on,
    };
    assert!(!all.state.fixes_pull_requests());
    let why = all.refuses(&turned("other", true));
    assert_eq!(why, CantSet::Gone("option"));
    let words = all.does(&turned(AUTO_FIX, true));
    assert!(
        words.starts_with("turned on \"Auto-fix pull requests\" of "),
        "{words}"
    );
    assert!(all.state.fixes_pull_requests());
    all.does(&turned(AUTO_FIX, false));
    assert!(!all.state.fixes_pull_requests() && all.state.options_on.is_empty());

    all.does(&turned(AUTO_FIX, true));
    let without = json!({"extensions": {"tools.meh": {"api": 16}}});
    all.does(&KeepExtension {
        extension: GITHUB.to_owned(),
        package: Package::new(without.to_string(), ""),
        source: None,
    });
    assert!(all.state.options_on.is_empty(), "it has none anymore");
    all.does(&KeepExtension {
        extension: GITHUB.to_owned(),
        package: Package::new(manifest.to_string(), ""),
        source: None,
    });

    all.does(&turned(AUTO_FIX, true));
    all.does(&Change::RemoveExtension {
        extension: GITHUB.to_owned(),
    });
    let why = all.refuses(&turned(AUTO_FIX, true));
    assert_eq!(why, CantSet::Gone("option"));
    all.does(&Change::TurnExtension {
        extension: GITHUB.to_owned(),
        on: true,
    });
    assert!(!all.state.fixes_pull_requests(), "it begins off again");
}

#[test]
fn one_that_ships_with_meh_leaves_only_its_files_when_its_removed() {
    let mut all = All::new();
    let project = all.project;
    let id: ExtensionId = "sentry".parse().unwrap();
    let extension = || "sentry".to_owned();
    let mut kept = InstalledExtension::without_files(&Package::new("{}", "a"));
    kept.installation = Some("0-0".to_owned());
    all.state.extensions.insert(extension(), kept.clone());
    let to_shop = json!({"label": "shop", "dsn": "https://a@acme.dev/1", "since_ms": 1});
    let to_shop: Destination = serde_json::from_value(to_shop).unwrap();
    let signed_in = |state: &mut State| {
        state.accounts.insert(id, SignedIn::default());
        state.destinations.insert(id, to_shop.clone());
    };
    signed_in(&mut all.state);
    all.does(&Change::ProjectChoice {
        project,
        by: extension(),
        choice: Some(json!(1)),
    });
    let removed = Change::RemoveExtension {
        extension: extension(),
    };
    all.does(&removed);
    assert!(!all.state.has_on("sentry"));
    assert!(all.state.accounts.is_empty() && all.state.destinations.is_empty());
    assert!(all.state.projects[&project].choices.is_empty());
    let mut left = all.state.extensions["sentry"].clone();
    assert_ne!(left.installation, kept.installation);
    left.installation = kept.installation.clone();
    assert_eq!(left, kept);

    signed_in(&mut all.state);
    all.state.forget_what_acts_while_off(NOW + 5);
    assert!(all.state.accounts.is_empty() && all.state.destinations.is_empty());
    let cleared = all.state.clone();
    all.state.forget_what_acts_while_off(NOW + 9);
    assert_eq!(all.state, cleared, "there's nothing left to forget");

    all.does(&Change::TurnExtension {
        extension: extension(),
        on: true,
    });
    signed_in(&mut all.state);
    let on = all.state.clone();
    all.state.forget_what_acts_while_off(NOW + 9);
    assert_eq!(all.state, on, "one that's on keeps them");
}

#[test]
fn connectors_and_skills_are_in_every_project_until_theyre_in_a_group() {
    let mut all = All::new();
    let (project, connector) = (all.project, all.connector);
    all.does(&Change::AddSkills {
        repository: "acme/skills".into(),
        group: None,
    });
    let has = |state: &State| {
        let skills = state.skills_for(project).count();
        let connectors = &state.projects[&project].connectors;
        (skills, connectors.contains(&connector))
    };
    assert_eq!(has(&all.state), (1, true));
    let work = |of| Change::Group {
        of,
        group: Some("Work".into()),
    };
    all.does(&work(Grouped::Skills("acme/skills".into())));
    all.does(&Change::UseIn {
        whose: connector.into(),
        from: ProjectScope::default(),
        used_in: LegacyScope::Group("Work".into()).into(),
    });
    assert_eq!(has(&all.state), (0, false));
    all.does(&work(Grouped::Project(project)));
    assert_eq!(has(&all.state), (1, true));
}

#[test]
fn an_answer_is_only_for_what_someone_saw() {
    let mut all = All::new();
    let device = all.device;
    let concern = TrustAlert::CopiedKey;
    let settle = SettleQuestion {
        device,
        question: concern,
        since_ms: None,
    };
    let resume = ResumeDevice {
        device,
        since_ms: None,
    };
    let its = |state: &mut State, since_ms| {
        let its = state.devices.get_mut(&device).unwrap();
        its.concerns = [(concern, since_ms)].into();
        its.suspended = Some(its.suspended_at(since_ms));
    };
    its(&mut all.state, 1);
    let (settles, resumes) = (settle.seen_in(&all.state), resume.seen_in(&all.state));
    its(&mut all.state, 2);
    let before = all.state.clone();
    let is_refused = |it| matches!(it, Err(CantSet::Refused(_)));
    assert!(is_refused(all.state.show(&settles, NOW)));
    assert!(is_refused(all.state.show(&resumes, NOW)));
    assert_eq!(all.state, before);
    all.state.show(&settle.seen_in(&before), NOW).unwrap();
    all.state.show(&resume.seen_in(&before), NOW).unwrap();
    all.state.show(&settles, NOW).unwrap();
    all.state.show(&resumes, NOW).unwrap();
    let its = &all.state.devices[&device];
    assert!(its.concerns.is_empty() && its.suspended.is_none());
}

#[test]
fn the_first_that_brings_a_command_keeps_it() {
    let mut state = State::default();
    let brings = |state: &mut State, id: &str, at: u64| {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "c1", "hosts": {"acme.dev": "Bearer"},
            "commands": {"acme": {"version": "1.2.3", "get": get}}});
        let ours = json!({"api": 11, "account": account});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let keeps = KeepExtension {
            extension: id.to_owned(),
            package: Package::new(manifest.to_string(), ""),
            source: None,
        };
        state.show(&keeps, at).unwrap();
    };
    let whose = |state: &State| state.whose_command("acme").map(|id| id.to_string());
    assert_eq!(whose(&state), None);
    for (at, id) in ["own:b", "own:a", "acme"].into_iter().enumerate() {
        brings(&mut state, id, NOW + at as u64);
        assert_eq!(whose(&state).as_deref(), Some("own:b"));
    }
    brings(&mut state, "own:b", NOW + 9);
    assert_eq!(
        whose(&state).as_deref(),
        Some("own:b"),
        "an update keeps it"
    );
    let turned = |on| Change::TurnExtension {
        extension: "own:b".to_owned(),
        on,
    };
    state.show(&turned(false), NOW + 10).unwrap();
    assert_eq!(whose(&state).as_deref(), Some("own:a"));
    state.show(&turned(true), NOW + 11).unwrap();
    assert_eq!(whose(&state).as_deref(), Some("own:a"), "it comes last now");
}

#[test]
fn two_people_who_change_different_things_both_keep_theirs() {
    let mut all = All::new();
    let project = all.project;
    let (script, cleanup) = (Some("npm ci".to_owned()), Some("rm -r out".to_owned()));
    for part in [
        SetupPart::Script(script.clone()),
        SetupPart::Cleanup(cleanup.clone()),
    ] {
        all.does(&Change::SetUpWorktrees { project, part });
    }
    let setup = Setup { script, cleanup };
    assert_eq!(all.state.projects[&project].setup, setup);

    let repository = || "acme/skills".to_owned();
    let adds = Change::AddSkills {
        repository: repository(),
        group: None,
    };
    all.does(&adds);
    all.does(&Change::AddSkills {
        repository: repository(),
        group: Some("Work".into()),
    });
    assert_eq!(
        all.state.skills["acme/skills"].group, None,
        "it was there already"
    );
}

#[test]
fn each_choice_of_telemetry_takes_the_place_of_the_one_before() {
    let mut all = All::new();
    assert_eq!(all.state.telemetry(), Telemetry::Basic);
    let levels = [Telemetry::Off, Telemetry::Diagnostics, Telemetry::Basic];
    for level in levels.into_iter().chain(levels.into_iter().rev()) {
        all.does(&Change::Telemetry { level });
        assert_eq!(all.state.telemetry(), level);
    }
}

#[test]
fn an_older_app_hears_that_it_has_to_update() {
    let mut all = All::new();
    let project = all.project;
    for old in [
        json!({"type": "project_setup", "project": project, "setup": {"script": "npm ci"}}),
        json!({"type": "pick_skills", "repository": "acme/skills", "picked": "all"}),
        json!({"type": "connector_for", "connector": "x", "is_for": null}),
        json!({"type": "diagnostics", "diagnostics": {"share": true}}),
        json!({"type": "reports", "to": "nobody"}),
        json!({"type": "full_reports", "on": true}),
    ] {
        let change = serde_json::from_value::<Change>(old).unwrap();
        let why = all.refuses(&change).to_string();
        assert!(why.contains("Update it"), "{why}");
        assert!(all.state.show(&change, NOW).is_err());
    }
}

#[test]
fn prompt_project_is_validated_capped_and_cleared_when_its_context_changes() {
    let mut all = All::new();
    let other = ProjectId::made_at(2);
    all.state.projects.insert(
        other,
        Project {
            name: "web".into(),
            ..Project::default()
        },
    );
    let extension: ExtensionId = "sentry".parse().unwrap();
    let mut kept = InstalledExtension::without_files(&Package::new("{}", "a"));
    kept.installation = Some("1-0".into());
    all.state.extensions.insert("sentry".into(), kept);

    assert_eq!(all.state.prompt_source(extension, "org/api".into()), None);
    let stale_source = PromptSource {
        extension,
        installation: Some("1-0".into()),
        account_since_ms: Some(10),
        source: "org/api".into(),
    };
    assert!(
        !all.state
            .remember_prompt_project(&stale_source, all.project)
    );

    all.state.accounts.insert(
        extension,
        SignedIn {
            installation: Some("1-0".into()),
            since_ms: 10,
            is_over: false,
        },
    );

    let captured = all
        .state
        .prompt_source(extension, "org/api".into())
        .expect("captured source");
    assert_eq!(captured, stale_source);
    assert!(
        !all.state
            .remember_prompt_project(&captured, all.chats.as_project())
    );
    assert!(
        !all.state
            .remember_prompt_project(&captured, ProjectId::made_at(99))
    );
    for bad in ["", "   ", "a\nb", "a\u{0000}b", &"a".repeat(129)] {
        assert_eq!(all.state.prompt_source(extension, bad.into()), None);
        let bad_source = PromptSource {
            source: bad.into(),
            ..captured.clone()
        };
        assert!(!all.state.remember_prompt_project(&bad_source, all.project));
    }

    assert!(all.state.remember_prompt_project(&captured, all.project));
    assert!(!all.state.remember_prompt_project(&captured, all.project));
    assert_eq!(
        all.state.prompt_project(extension, "org/api"),
        Some(all.project)
    );
    assert!(all.state.remember_prompt_project(&captured, other));
    assert_eq!(all.state.prompt_project(extension, "org/api"), Some(other));

    for i in 0..(MAX_PROMPT_PROJECTS + 5) {
        let source = all
            .state
            .prompt_source(extension, format!("source-{i:03}"))
            .unwrap();
        assert!(all.state.remember_prompt_project(&source, all.project));
    }
    assert_eq!(
        all.state.prompt_projects[&extension].sources.len(),
        MAX_PROMPT_PROJECTS
    );
    assert_eq!(
        all.state.prompt_project(extension, "source-068"),
        Some(all.project)
    );

    all.state.accounts.get_mut(&extension).unwrap().since_ms = 20;
    assert_eq!(all.state.prompt_project(extension, "source-068"), None);
    assert!(!all.state.remember_prompt_project(&captured, all.project));
    let wrong_install = PromptSource {
        installation: Some("2-0".into()),
        account_since_ms: Some(20),
        ..captured.clone()
    };
    assert!(
        !all.state
            .remember_prompt_project(&wrong_install, all.project)
    );

    let fresh = all
        .state
        .prompt_source(extension, "fresh".into())
        .expect("fresh source");
    assert!(all.state.remember_prompt_project(&fresh, all.project));
    assert_eq!(all.state.prompt_projects[&extension].sources.len(), 1);
    assert_eq!(
        all.state.prompt_project(extension, "fresh"),
        Some(all.project)
    );

    all.state.remove_project(all.project);
    assert_eq!(all.state.prompt_project(extension, "fresh"), None);
    assert!(all.state.prompt_projects.is_empty());

    let web = all
        .state
        .prompt_source(extension, "org/web".into())
        .unwrap();
    assert!(all.state.remember_prompt_project(&web, other));
    all.does(&Change::TurnExtension {
        extension: "sentry".into(),
        on: false,
    });
    assert!(all.state.prompt_projects.is_empty());
    assert_eq!(all.state.prompt_project(extension, "org/web"), None);
    assert!(!all.state.remember_prompt_project(&web, other));
}
