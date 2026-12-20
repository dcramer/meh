use super::*;
use crate::keys::DeviceKey;
use serde_json::json;

fn computer(name: &str) -> Device {
    let key = DeviceKey::generate().public();
    Device::new(name.into(), DeviceKind::Computer, key)
}

#[test]
fn a_suspension_says_what_was_wrong_but_not_that_the_device_was_new() {
    let mut device = computer("gpu-01");
    device.concerns.insert(Concern::Joined, 1);
    assert_eq!(device.suspended_at(2).why, None);
    device.concerns.insert(Concern::CopiedKey, 1);
    assert_eq!(device.suspended_at(2).why, Some(Concern::CopiedKey));
}

#[test]
fn a_concern_from_a_newer_gateway_is_still_a_concern() {
    let concerns = json!({"joined": 1, "left_the_country": 2});
    let concerns: BTreeMap<Concern, u64> = serde_json::from_value(concerns).unwrap();
    assert_eq!(
        concerns,
        [(Concern::Joined, 1), (Concern::Unknown, 2)].into()
    );
    let text = r#"{"left_the_country": 2}"#;
    let concerns: BTreeMap<Concern, u64> = serde_json::from_str(text).unwrap();
    assert_eq!(concerns, [(Concern::Unknown, 2)].into());
}

#[test]
fn full_details_never_go_to_mehs_own() {
    let all = Diagnostics {
        share: Some(true),
        dsn: None,
        full: true,
    };
    assert!(all.is_on() && !all.is_full());
}

#[test]
fn an_older_worker_can_still_read_a_project() {
    let project = serde_json::to_value(Project::default()).unwrap();
    for list in ["allowed", "rules"] {
        assert_eq!(project[list], serde_json::json!([]), "{list}");
    }
    assert_eq!(project["servers"], json!({}));
    assert_eq!(project["archiving"]["merged_after_ms"], 60 * 60 * 1000);
    let mut older = project;
    older["allowed"] = serde_json::json!([ProfileId::made_at(1)]);
    older["servers"] = json!({"docs": {"type": "command", "command": "docs"}});
    older["rules"] = serde_json::json!([{"when": "**", "note": "Test it."}]);
    let read: Project = serde_json::from_value(older).unwrap();
    assert_eq!(read, Project::default());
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
    let chats = state.chats().map(|id| &state.projects[&id]);
    let chats: BTreeSet<_> = chats.map(|it| (&*it.name, it.group.as_deref())).collect();
    let both = [("Chats", None), ("Chats in Work", Some("Work"))];
    assert_eq!(chats, BTreeSet::from(both));
    assert_eq!(state.real_projects().count(), 0);
    for (id, profile) in &state.profiles {
        let chats = state.chats_of(*id).unwrap();
        assert_eq!(state.projects[&chats].group, profile.group);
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
    state.devices.get_mut(&id).unwrap().concerns = [(Concern::CopiedKey, 1)].into();
    state.settle(1);
    assert_eq!(its(&state), 1);
    let suspended = state.devices[&id].suspended_at(2);
    state.devices.get_mut(&id).unwrap().suspended = Some(suspended);
    state.settle(3);
    assert_eq!(its(&state), 0);
    let why = state.devices[&id].suspended.unwrap().why;
    assert_eq!(why, Some(Concern::CopiedKey), "that's still told");
}
