use super::*;
use meh_link::{
    api::permissions::{Question, RequestedSkill},
    keys::DeviceKey,
    pairing::DeviceKind,
};
use serde_json::{Value, json};

const WHERE: &str = "Review it in the desktop app.";

fn index_with(kind: DeviceKind, change: Value) -> (Index, DeviceId, PermissionId) {
    let (app, id) = (DeviceId::made_at(1), PermissionId::made_at(1));
    let mut index = Index::default();
    let device = Device::new("desk".into(), kind, DeviceKey::generate().public());
    index.state.devices.insert(app, device);
    let mut request = json!({"thread": ThreadId::made_at(1), "state": "waiting",
        "scopes": ["admin"], "format": FORMAT, "title": "Add Toy?", "says": "Claude asks",
        "where_to_answer": WHERE, "asked_ms": 5});
    let change = change.as_object().unwrap().clone();
    request.as_object_mut().unwrap().extend(change);
    let request = serde_json::from_value(request).unwrap();
    index.permissions.insert(id, request);
    (index, app, id)
}

fn answers(kind: DeviceKind, change: Value) -> (bool, bool, Option<String>) {
    let (index, app, id) = index_with(kind, change);
    let row = row(&index, Some(app), id).unwrap();
    (row.can_review, row.can_decline, row.where_to_answer)
}

#[test]
fn any_client_reviews_when_it_has_the_required_scopes() {
    let elsewhere = || Some(WHERE.to_owned());
    let turned_off = || Some(APPROVE_ELSEWHERE.to_owned());
    let newer = || Some(NEEDS_A_NEWER_APP.to_owned());
    let (app, phone) = (DeviceKind::App, DeviceKind::Phone);
    for (kind, change, expected) in [
        (app, json!({}), (true, true, None)),
        (phone, json!({}), (false, true, turned_off())),
        (phone, json!({"scopes": ["manage"]}), (true, true, None)),
        (
            phone,
            json!({"scopes": ["manage"], "format": FORMAT + 1}),
            (false, true, newer()),
        ),
        (app, json!({"format": FORMAT + 1}), (false, true, newer())),
        (app, json!({"scopes": ["moon"]}), (false, true, elsewhere())),
        (app, json!({"scopes": []}), (false, true, elsewhere())),
        (
            app,
            json!({"scopes": ["moon"], "where_to_answer": ""}),
            (false, true, None),
        ),
        (DeviceKind::Computer, json!({}), (false, false, elsewhere())),
        (app, json!({"state": "approved"}), (false, false, None)),
        (app, json!({"state": "done"}), (false, false, None)),
        (app, json!({"state": "from_later"}), (false, false, None)),
    ] {
        assert_eq!(answers(kind, change.clone()), expected, "{kind:?} {change}");
    }

    let (mut index, phone_id, id) = index_with(phone, json!({}));
    index
        .state
        .devices
        .get_mut(&phone_id)
        .unwrap()
        .turn(Scope::Admin, true);
    let r = row(&index, Some(phone_id), id).unwrap();
    assert_eq!(
        (r.can_review, r.can_decline, r.where_to_answer),
        (true, true, None)
    );

    index
        .state
        .devices
        .get_mut(&phone_id)
        .unwrap()
        .turn(Scope::Operate, false);
    let r = row(&index, Some(phone_id), id).unwrap();
    assert_eq!(
        (r.can_review, r.can_decline, r.where_to_answer),
        (false, false, turned_off())
    );
}

#[test]
fn an_app_the_gateway_doesnt_list_answers_nothing() {
    let (index, _, id) = index_with(DeviceKind::App, json!({}));
    for app in [None, Some(DeviceId::made_at(9))] {
        let row = row(&index, app, id).unwrap();
        assert!(!row.can_review && !row.can_decline);
    }
}

#[test]
fn what_went_wrong_shows_only_while_it_waits_again() {
    for (state, trouble) in [("waiting", Some("No answer")), ("approved", None)] {
        let change = json!({"state": state, "trouble": "No answer"});
        let (index, app, id) = index_with(DeviceKind::App, change);
        let row = row(&index, Some(app), id).unwrap();
        assert_eq!(row.trouble.as_deref(), trouble, "{state}");
    }
}

#[test]
fn a_request_thats_over_is_one_line_and_the_gateway_wrote_it() {
    for (state, says, expected) in [
        ("waiting", "Claude asks", ("Add Toy?", "Claude asks")),
        (
            "approved",
            "You allowed this",
            ("Add Toy?", "You allowed this"),
        ),
        ("done", "You added Toy", ("You added Toy", "")),
        ("declined", "You didn't add Toy", ("You didn't add Toy", "")),
        ("over", "Claude took it back", ("Claude took it back", "")),
        ("over", "", ("Add Toy?", "")),
    ] {
        let change = json!({"state": state, "says": says});
        let (index, app, id) = index_with(DeviceKind::App, change);
        let row = row(&index, Some(app), id).unwrap();
        assert_eq!((row.title.as_str(), row.says.as_str()), expected, "{state}");
    }
}

#[test]
fn a_thread_has_its_own_requests_oldest_first_and_an_older_gateway_has_none() {
    let (mut index, app, first) = index_with(DeviceKind::App, json!({}));
    let thread = index.permissions[&first].thread;
    let [earlier, elsewhere] = [2, 3].map(PermissionId::made_at);
    let request = index.permissions[&first].clone();
    let asked = |asked_ms, title: &str| PermissionRequest {
        asked_ms,
        title: title.into(),
        ..request.clone()
    };
    index.permissions.insert(earlier, asked(2, "Add Bell?"));
    let its = PermissionRequest {
        thread: ThreadId::made_at(7),
        ..asked(1, "Add Car?")
    };
    index.permissions.insert(elsewhere, its);
    let ids: Vec<_> = rows(&index, Some(app), thread)
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(ids, [earlier, first]);
    assert_eq!(waiting_title(&index, thread), Some("Add Toy?"));
    let newest = index.permissions.get_mut(&first).unwrap();
    newest.state = PermissionState::Approved;
    assert_eq!(waiting_title(&index, thread), Some("Add Bell?"));
    index.permissions.clear();
    assert_eq!(rows(&index, Some(app), thread), []);
    assert_eq!(waiting_title(&index, thread), None);
}

#[test]
fn a_yes_carries_the_hash_and_there_is_none_to_what_cant_be_shown() {
    let id = PermissionId::made_at(1);
    let asked = |format| PermissionQuestion {
        question: Question::default(),
        hash: "0f".into(),
        format,
    };
    let none = BTreeSet::new();
    let yes = approval(id, &asked(FORMAT), &none).unwrap();
    assert_eq!((yes.hash.as_str(), yes.format), ("0f", FORMAT));
    assert!(can_show(&asked(FORMAT)));
    assert_eq!(approval(id, &asked(FORMAT + 1), &none), None);
}

#[test]
fn a_yes_names_what_is_left_out_and_there_is_none_to_nothing() {
    let skill = |id: &str| RequestedSkill {
        id: id.into(),
        ..RequestedSkill::default()
    };
    let asked = PermissionQuestion {
        question: Question {
            skills: vec![skill("a"), skill("b")],
            ..Question::default()
        },
        hash: "0f".into(),
        format: FORMAT,
    };
    let yes = |leaves_out: &[&str]| {
        let leaves_out = leaves_out.iter().map(|id| (*id).to_owned()).collect();
        approval(PermissionId::made_at(1), &asked, &leaves_out)
    };
    assert!(yes(&[]).unwrap().leaves_out.is_empty());
    let one = yes(&["b"]).unwrap();
    assert_eq!(
        (one.hash.as_str(), one.leaves_out),
        ("0f", ["b".into()].into())
    );
    assert_eq!(yes(&["a", "b"]), None);
}

#[test]
fn awaited_rows_respect_live_state_scopes_and_device_kind() {
    use meh_link::{
        api::{
            Listed,
            connectors::{ConnectorState, Key, WayIn},
            permissions::{AwaitedAuth, AwaitedSignIn},
        },
        shared::{Connector, McpServer, Project, ProjectScope, ToolOwner},
    };
    use meh_proto::id::{ConnectorId, ProfileId, ProjectId};
    use meh_testing::thread_summary;

    let (app, phone) = (DeviceId::made_at(1), DeviceId::made_at(2));
    let (project, thread) = (ProjectId::made_at(1), ThreadId::made_at(1));
    let [oauth_id, key_id] = [10, 11].map(ConnectorId::made_at);
    let mut index = Index::default();
    index.state.devices.insert(
        app,
        Device::new(
            "desk".into(),
            DeviceKind::App,
            DeviceKey::generate().public(),
        ),
    );
    index.state.devices.insert(
        phone,
        Device::new(
            "phone".into(),
            DeviceKind::Phone,
            DeviceKey::generate().public(),
        ),
    );
    index.state.projects.insert(
        project,
        Project {
            name: "meh".into(),
            ..Project::default()
        },
    );
    index.threads.insert(
        thread,
        Listed::new(
            app,
            project,
            thread_summary("add fal", ProfileId::made_at(1), 1),
        ),
    );
    index.state.connectors.insert(
        oauth_id,
        Connector {
            name: "Fal".into(),
            server: McpServer::Http {
                url: "https://mcp.fal.ai/mcp-relay".into(),
                secrets: Default::default(),
                sign_in: true,
            },
            used_in: ProjectScope::default(),
        },
    );
    index.state.connectors.insert(
        key_id,
        Connector {
            name: "Acme".into(),
            server: McpServer::Http {
                url: "https://mcp.acme.dev/mcp".into(),
                secrets: Default::default(),
                sign_in: false,
            },
            used_in: ProjectScope::default(),
        },
    );
    index.connectors.insert(
        key_id,
        ConnectorState {
            way_in: WayIn::WantsKey {
                name: "acme_key".into(),
                shown_as: "X-API-Key".into(),
            },
            ..ConnectorState::default()
        },
    );
    index.awaited_sign_ins.insert(
        thread,
        vec![
            AwaitedSignIn {
                whose: oauth_id.into(),
                permission: None,
                needs: AwaitedAuth::SignIn,
            },
            AwaitedSignIn {
                whose: key_id.into(),
                permission: None,
                needs: AwaitedAuth::SignIn,
            },
        ],
    );

    assert_eq!(awaited_key_header(&index, key_id.into()), "X-API-Key");
    assert_eq!(awaited_key_header(&index, oauth_id.into()), "Authorization");

    let desk_rows = awaited_rows(&index, Some(app), thread, |owner| {
        (owner == ToolOwner::Connector(oauth_id)).then(|| "Finish in your browser".to_owned())
    });
    assert_eq!(desk_rows.len(), 2);
    assert_eq!(desk_rows[0].kind, AwaitedSignInKind::SignIn);
    assert_eq!(
        desk_rows[0].in_progress.as_deref(),
        Some("Finish in your browser")
    );
    assert!(desk_rows[0].can_act);
    assert_eq!(desk_rows[1].kind, AwaitedSignInKind::Key);
    assert!(desk_rows[1].can_act);
    assert_eq!(desk_rows[1].button, "Add a key…");

    let phone_rows = awaited_rows(&index, Some(phone), thread, |_| None);
    assert_eq!(phone_rows.len(), 2);
    assert!(phone_rows[0].can_act, "mobile can sign in");
    assert!(!phone_rows[1].can_act, "phone defaults to admin off");
    assert_eq!(phone_rows[1].elsewhere.as_deref(), Some(ADD_KEY_ELSEWHERE));

    index
        .state
        .devices
        .get_mut(&phone)
        .unwrap()
        .turn(Scope::Admin, true);
    let phone_admin_rows = awaited_rows(&index, Some(phone), thread, |_| None);
    assert!(
        phone_admin_rows[1].can_act,
        "phone with admin can add a key"
    );
    assert_eq!(phone_admin_rows[1].elsewhere, None);

    index
        .state
        .devices
        .get_mut(&phone)
        .unwrap()
        .turn(Scope::Manage, false);
    let phone_no_manage = awaited_rows(&index, Some(phone), thread, |_| None);
    assert!(!phone_no_manage[0].can_act);
    assert_eq!(
        phone_no_manage[0].elsewhere.as_deref(),
        Some(SIGN_IN_ELSEWHERE)
    );

    index.connectors.insert(
        oauth_id,
        ConnectorState {
            way_in: WayIn::SignedIn {
                who: None,
                since_ms: Some(1),
            },
            ..ConnectorState::default()
        },
    );
    index.connectors.insert(
        key_id,
        ConnectorState {
            way_in: WayIn::Keys {
                each: vec![Key::default()],
            },
            ..ConnectorState::default()
        },
    );
    assert!(awaited_rows(&index, Some(app), thread, |_| None).is_empty());
}
