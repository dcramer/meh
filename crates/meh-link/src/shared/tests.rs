use super::*;
use crate::{api::extensions::AddRepository, keys::DeviceKey, shared::setting::Setting as _};
use serde_json::{Value, json};

fn computer(name: &str) -> Device {
    let key = DeviceKey::generate().public();
    Device::new(name.into(), DeviceKind::Computer, key)
}

#[test]
fn a_suspension_says_what_was_wrong_but_not_that_the_device_was_new() {
    let mut device = computer("gpu-01");
    device.concerns.insert(TrustAlert::Joined, 1);
    assert_eq!(device.suspended_at(2).why, None);
    device.concerns.insert(TrustAlert::CopiedKey, 1);
    assert_eq!(device.suspended_at(2).why, Some(TrustAlert::CopiedKey));
}

#[test]
fn a_profile_from_a_later_meh_isnt_taken_for_a_removed_one() {
    let (later, gone) = (ProfileId::made_at(1), ProfileId::made_at(2));
    let mut state = json!(State::default());
    let its = json!({"name": "Pi", "harness": "pi", "account": {"type": "from_later"}});
    state["profiles"] = json!({later.to_string(): its});
    let state: State = serde_json::from_value(state).unwrap();
    assert!(state.has_profile(later) && !state.has_profile(gone));
    let why = |id| state.profile(id).unwrap_err();
    assert_eq!(why(later), "Update meh to use that profile");
    assert_eq!(why(gone), "That profile was removed");
}

#[test]
fn a_concern_from_a_newer_gateway_is_still_a_concern() {
    let concerns = json!({"joined": 1, "left_the_country": 2});
    let concerns: BTreeMap<TrustAlert, u64> = serde_json::from_value(concerns).unwrap();
    assert_eq!(
        concerns,
        [(TrustAlert::Joined, 1), (TrustAlert::Unknown, 2)].into()
    );
    let text = r#"{"left_the_country": 2}"#;
    let concerns: BTreeMap<TrustAlert, u64> = serde_json::from_str(text).unwrap();
    assert_eq!(concerns, [(TrustAlert::Unknown, 2)].into());
}

#[test]
fn what_went_to_a_sentry_of_your_own_never_goes_to_ours() {
    let share = |json| {
        let read: Diagnostics = serde_json::from_str(json).unwrap();
        read.share
    };
    let own = r#"{"share": true, "dsn": "https://a@example.com/1", "full": true}"#;
    assert_eq!(share(own), Some(false));
    assert_eq!(share(r#"{"share": true, "dsn": null}"#), Some(true));
    assert_eq!(share(r#"{"share": false}"#), Some(false));
    assert_eq!(share("{}"), None);
}

#[test]
fn a_profile_called_after_its_agent_doesnt_take_the_agent_out_of_reports() {
    let mut state = State::default();
    let device = computer("gpu-01");
    state.devices.insert(DeviceId::made_at(1), device);
    let project = Project {
        name: "claude".into(),
        ..Project::default()
    };
    state.projects.insert(ProjectId::made_at(1), project);
    state.spaces.insert(
        meh_proto::id::SpaceId::made_at(1),
        SpaceRef {
            name: "Secret launch".into(),
            group: None,
            thread_id: None,
            linked_projects: Default::default(),
        },
    );
    let chats = ChatRoom {
        group: Some("Acme".to_owned()),
        ..ChatRoom::default()
    };
    state.chats.insert(ChatId::made_at(1), chats);
    for (at, name) in ["Claude", "Work Claude"].into_iter().enumerate() {
        let profile = Profile {
            name: name.to_owned(),
            harness: Harness::ClaudeCode,
            account: Account::key("sk-1234"),
            group: None,
        };
        state
            .profiles
            .insert(ProfileId::made_at(at as u64), profile);
    }
    let names: Vec<_> = state.names_people_gave().collect();
    assert_eq!(
        names,
        [
            "gpu-01",
            "claude",
            "Secret launch",
            "Chats in Acme",
            "Work Claude"
        ]
    );
}

#[test]
fn remotes_match_however_they_are_written() {
    let same = [
        "git@github.com:acme/api.git",
        "https://github.com/acme/api",
        "https://github.com/Acme/api.git/",
        "ssh://git@github.com/acme/api",
    ];
    assert!(same.iter().all(|remote| same_remote(remote, same[0])));
    assert!(!same_remote(same[0], "git@github.com:acme/web.git"));
    assert!(!same_remote(same[0], "git@gitlab.com:acme/api.git"));
    let elsewhere = "http://evil.example/x@github.com/acme/api";
    assert!(!same_remote(same[0], elsewhere));
}

#[test]
fn repositories_share_an_owner_only_on_the_same_host() {
    let api = "git@github.com:acme/api.git";
    assert!(same_owner(api, "https://github.com/Acme/web"));
    assert!(!same_owner(api, "https://github.com/dana/web"));
    assert!(!same_owner(api, "https://gitlab.com/acme/web"));
    assert!(!same_owner(
        api,
        "http://evil.example/x@github.com/acme/web"
    ));
    assert!(!same_owner("/srv/api", "/srv/web"));
    assert!(!same_owner("github.com/api", "github.com/web"));
}

#[test]
fn each_group_a_profile_is_in_gets_one_place_for_chats() {
    let mut state = State::default();
    for (at, group) in [None, None, Some("Work")].into_iter().enumerate() {
        let profile = Profile {
            name: "Codex".to_owned(),
            harness: Harness::Codex,
            account: Account::key("sk-1234"),
            group: group.map(str::to_owned),
        };
        let id = ProfileId::made_at(at as u64);
        state.profiles.insert(id, profile);
    }
    state.settle(1);
    let chats = state.chats.values();
    let chats: BTreeSet<_> = chats.map(|it| (it.name(), it.group.as_deref())).collect();
    let both = [("Chats", None), ("Chats in Work", Some("Work"))];
    let both = both.map(|(name, group)| (name.to_owned(), group));
    assert_eq!(chats, BTreeSet::from(both));
    assert_eq!(state.projects, BTreeMap::new(), "a chat is no project");
    for (id, profile) in &state.profiles {
        let chats = state.chat_of(*id).unwrap();
        assert_eq!(state.chats[&chats].group, profile.group);
    }
    let settled = state.clone();
    state.settle(2);
    assert_eq!(state, settled, "there's nothing left to settle");
    let mut none = State::default();
    none.settle(1);
    assert_eq!(none, State::default());
}

#[test]
fn suspending_a_device_answers_what_was_asked_about_it() {
    let id = DeviceId::made_at(1);
    let mut state = State::default();
    state.devices.insert(id, computer("gpu-01"));
    let its = |state: &State| state.devices[&id].concerns.len();
    state.devices.get_mut(&id).unwrap().concerns = [(TrustAlert::CopiedKey, 1)].into();
    state.settle(1);
    assert_eq!(its(&state), 1);
    let suspended = state.devices[&id].suspended_at(2);
    state.devices.get_mut(&id).unwrap().suspended = Some(suspended);
    state.settle(3);
    assert_eq!(its(&state), 0);
    let why = state.devices[&id].suspended.unwrap().why;
    assert_eq!(why, Some(TrustAlert::CopiedKey), "that's still told");
}

#[test]
fn repositories_that_look_alike_have_their_skills_under_different_names() {
    let mut state = State::default();
    for repository in [
        "acme/a-b",
        "acme/a-b-2",
        "acme/a.b",
        "acme/a_b",
        "dana/skills",
    ] {
        state.skills.insert(repository.into(), Skills::default());
    }
    let sources = [
        ("acme/a-b", "acme-a-b"),
        ("acme/a-b-2", "acme-a-b-2"),
        ("acme/a.b", "acme-a-b-3"),
        ("acme/a_b", "acme-a-b-4"),
        ("dana/skills", "dana-skills"),
    ];
    let sources = sources.map(|(repository, source)| (repository, source.to_owned()));
    assert_eq!(state.skill_sources(), sources.into());
}

#[test]
fn a_repository_listed_before_goes_on_with_any_sign_in() {
    const ITS: &str = "acme/tools";
    let listed = |its: &str| -> State {
        let mut state = json!(State::default());
        state["extension_repositories"] = json!({ITS: serde_json::from_str::<Value>(its).unwrap()});
        serde_json::from_value(state).unwrap()
    };
    let before = listed("{}");
    assert_eq!(before.sign_in_use(ITS), SignInUse::Always);
    assert_eq!(json!(before)["extension_repositories"][ITS], json!({}));
    let mut state = listed(r#"{"sign_in": "never"}"#);
    assert_eq!(state.sign_in_use(ITS), SignInUse::Never);
    assert_eq!(state.sign_in_use("acme/other"), SignInUse::Never);
    let adds = AddRepository {
        repository: ITS.to_owned(),
    };
    adds.apply(&mut state, 1).unwrap();
    assert_eq!(state.sign_in_use(ITS), SignInUse::Always);
}

#[test]
fn an_extension_used_by_a_space_counts_as_used_on_its_device() {
    let mut state = State::default();
    let device = DeviceId::made_at(1);
    let space = meh_proto::id::SpaceId::made_at(2);
    let key = crate::keys::DeviceKey::generate().public();
    let mut computer = Device::new("atlas".into(), DeviceKind::Computer, key);
    computer.group = Some("Work".into());
    state.devices.insert(device, computer);
    state.spaces.insert(
        space,
        SpaceRef {
            name: "Launch".into(),
            group: Some("Work".into()),
            thread_id: None,
            linked_projects: Default::default(),
        },
    );
    let scope: ProjectScope = serde_json::from_value(json!({"group": "Work"})).unwrap();
    let other: ProjectScope = serde_json::from_value(json!({"group": "Personal"})).unwrap();
    state.extensions_used_in.insert("own:ext".into(), scope);
    state.extensions_used_in.insert("own:other".into(), other);
    assert!(state.uses(space, "own:ext"));
    assert!(state.is_used_on(device, "own:ext"));
    assert!(!state.is_used_on(device, "own:other"));
}

#[test]
fn a_space_inherits_linked_project_extensions_and_panel_resources() {
    use meh_proto::extension::{ExtensionId, InstalledExtension, Package};

    let mut state = State::default();
    let [api, web, local, dots] = [1, 2, 3, 4].map(ProjectId::made_at);
    let space = meh_proto::id::SpaceId::made_at(10);
    let empty_space = meh_proto::id::SpaceId::made_at(11);
    let dots_space = meh_proto::id::SpaceId::made_at(12);
    state.projects.insert(
        api,
        Project {
            name: "api".into(),
            remote: Some("github.com/acme/api".into()),
            ..Project::default()
        },
    );
    state.projects.insert(
        web,
        Project {
            name: "web".into(),
            remote: Some("github.com/acme/web".into()),
            ..Project::default()
        },
    );
    state.projects.insert(
        local,
        Project {
            name: "local".into(),
            ..Project::default()
        },
    );
    state.projects.insert(
        dots,
        Project {
            name: "dots".into(),
            remote: Some("https://github.com/acme/...".into()),
            ..Project::default()
        },
    );
    state.spaces.insert(
        space,
        SpaceRef {
            name: "Launch".into(),
            group: None,
            thread_id: None,
            linked_projects: [api, web].into(),
        },
    );
    state.spaces.insert(
        empty_space,
        SpaceRef {
            name: "Notes".into(),
            group: None,
            thread_id: None,
            linked_projects: [local].into(),
        },
    );
    state.spaces.insert(
        dots_space,
        SpaceRef {
            name: "Dots".into(),
            group: None,
            thread_id: None,
            linked_projects: [dots].into(),
        },
    );

    let account = json!({
        "authorize": "https://dibs.example/a",
        "token": "https://dibs.example/t",
        "client": "meh",
        "hosts": {"dibs.example": "Bearer"}
    });
    let dibs_manifest = json!({
        "name": "dibs",
        "extensions": {
            "tools.meh": {
                "api": 21,
                "name": "dibs",
                "opt_in": true,
                "panel": {"name": "dibs", "icon": "armchair"},
                "resources": {"board": "dibs://board/{repository}"},
                "account": account
            }
        }
    });
    let changes_manifest = json!({
        "name": "changes",
        "extensions": {
            "tools.meh": {
                "api": 11,
                "scopes": {"changes": true},
                "panel": {"name": "Changes", "icon": "diff"}
            }
        }
    });
    let graph_manifest = json!({
        "name": "graph",
        "extensions": {
            "tools.meh": {
                "api": 17,
                "panel": {"name": "Graph", "icon": "network"}
            }
        }
    });
    for (id, manifest) in [
        ("dibs", dibs_manifest),
        ("changes", changes_manifest),
        ("graph", graph_manifest),
    ] {
        let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
        state.extensions.insert(id.to_owned(), kept);
    }
    let dibs_id: ExtensionId = "dibs".parse().unwrap();
    state.accounts.insert(
        dibs_id,
        crate::shared::SignedIn {
            installation: None,
            since_ms: 1,
            is_over: false,
        },
    );

    let only_web: ProjectScope = serde_json::from_value(json!({"project": web})).unwrap();
    state.extensions_used_in.insert("dibs".into(), only_web);

    assert!(state.uses(space, "dibs"));
    assert!(!state.uses(empty_space, "dibs"));
    assert_eq!(
        state.github_repository_for(space, Some("dibs")).as_deref(),
        Some("acme/web")
    );
    assert_eq!(
        state.panel_resources("dibs", space.into()),
        Some([("board".into(), "dibs://board/acme/web".into())].into())
    );
    assert!(state.shows_panel_in("dibs", space.into()));
    assert!(!state.shows_panel_in("dibs", empty_space.into()));

    assert!(state.shows_panel_in("graph", space.into()));
    assert!(state.shows_panel_in("graph", empty_space.into()));
    assert!(!state.shows_panel_in("changes", space.into()));
    assert!(state.shows_panel_in("changes", api.into()));

    let mut client_state = state.clone();
    client_state.only_facts();
    assert!(client_state.shows_panel_in("dibs", space.into()));
    assert!(!client_state.shows_panel_in("dibs", empty_space.into()));
    assert!(client_state.shows_panel_in("graph", space.into()));
    assert!(!client_state.shows_panel_in("changes", space.into()));
    assert!(client_state.shows_panel_in("changes", api.into()));

    state
        .extensions_used_in
        .insert("dibs".into(), ProjectScope::default());
    assert_eq!(
        state.github_repository_for(space, Some("dibs")).as_deref(),
        Some("acme/api")
    );
    let gateway_with_facts = state.clone().with_facts();
    assert!(!gateway_with_facts.shows_panel_in("dibs", dots_space.into()));
    let mut client_dots = state.clone();
    client_dots.only_facts();
    assert!(!client_dots.shows_panel_in("dibs", dots_space.into()));

    let mut except_both = ProjectScope::default();
    except_both.turn_project(api, &state.projects[&api], false);
    except_both.turn_project(web, &state.projects[&web], false);
    state.extensions_used_in.insert("dibs".into(), except_both);
    assert_eq!(state.github_repository_for(space, Some("dibs")), None);
    assert_eq!(state.panel_resources("dibs", space.into()), None);
    assert!(!state.shows_panel_in("dibs", space.into()));

    let [global_c, web_c] = [20, 21].map(ConnectorId::made_at);
    let server = McpServer::Command {
        command: "tool".into(),
        args: vec![],
        secrets: vec![],
    };
    state.connectors.insert(
        global_c,
        Connector {
            name: "Tracker".into(),
            server: server.clone(),
            used_in: ProjectScope::default(),
        },
    );
    state.connectors.insert(
        web_c,
        Connector {
            name: "Tracker".into(),
            server,
            used_in: serde_json::from_value(json!({"project": web})).unwrap(),
        },
    );
    assert_eq!(state.connectors_for(space.into()), [global_c].into());
}

#[test]
fn a_project_is_named_with_its_repository_on_github() {
    let named = |remote: Option<&str>| {
        let project = Project {
            name: "web\nsite".into(),
            remote: remote.map(str::to_owned),
            ..Project::default()
        };
        project.name_with_repository()
    };
    assert_eq!(
        named(Some("git@github.com:acme/web.git")),
        "web site (acme/web)"
    );
    assert_eq!(named(Some("/home/dana/web")), "web site");
    assert_eq!(named(None), "web site");
}
