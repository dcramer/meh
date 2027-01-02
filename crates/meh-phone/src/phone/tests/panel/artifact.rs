use super::*;
use meh_proto::{
    artifact::{ArtifactKind, ArtifactSummary},
    id::{ArtifactId, ThreadId},
};

fn may_only(bench: &mut Bench, scopes: &[&str]) {
    let me = bench.actor.board.link.as_ref().unwrap().paired().device;
    bench.actor.board.index.beneath(|index| {
        let mut device = meh_link::shared::Device::new(
            "Phone".to_owned(),
            meh_link::pairing::DeviceKind::Phone,
            meh_link::keys::DeviceKey::generate().public(),
        );
        device.may = Some(scopes.iter().map(|its| (*its).to_owned()).collect());
        index.state.devices.insert(me, device);
    });
}

fn add_artifact(bench: &mut Bench, id: ArtifactId, name: &str, owner: ThreadId) {
    let summary = ArtifactSummary {
        id,
        kind: ArtifactKind::Widget,
        name: name.to_owned(),
        icon: None,
        owner,
        owner_device: None,
        ownership_generation: 0,
        latest_version: 1,
        state_rev: 0,
        state_schema_version: 1,
        has_errors: false,
        is_sandboxed: false,
        created_at_ms: 1,
        updated_at_ms: 1,
        archived_at_ms: None,
    };
    bench.actor.board.index.beneath(|index| {
        index.artifacts.insert(id, summary);
    });
}

#[test]
fn artifact_compose_prefills_focused_and_falls_back_on_expired_thread() {
    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(77);
    add_artifact(&mut its.bench, art, "City Map", thread);

    its.heard.clear();
    its.ask(json!({
        "ask": "artifact_compose",
        "thread": thread,
        "artifact": art,
        "name": "City Map",
        "text": "Blocked by in-flight attachment",
        "attaching_thread": true,
    }));
    let heard = std::mem::take(&mut its.heard);
    assert!(
        !heard.iter().any(|ev| ev["heard"] == "replace_draft"),
        "in-flight thread attachment must block artifact prefill: {heard:?}"
    );
    assert!(
        heard.iter().any(|ev| ev["heard"] == "toasts"),
        "blocked prefill must toast: {heard:?}"
    );

    its.ask(json!({
        "ask": "artifact_compose",
        "thread": thread,
        "artifact": art,
        "name": "City Map",
        "text": "Fix runtime error",
    }));
    let heard = std::mem::take(&mut its.heard);
    assert!(
        heard.iter().any(|ev| {
            ev["heard"] == "replace_draft"
                && ev["key"] == json!(thread)
                && ev["text"] == "Fix runtime error"
                && ev["focus"] == true
        }),
        "mobile artifact prefill must emit replace_draft with focus: true: {heard:?}"
    );
    assert!(
        heard.iter().any(|ev| {
            ev["heard"] == "artifact_origin"
                && ev["key"] == json!(thread)
                && ev["from_panel"] == true
        }),
        "mobile artifact prefill must emit artifact_origin from_panel: {heard:?}"
    );

    its.ask(json!({
        "ask": "artifact_compose",
        "thread": thread,
        "artifact": art,
        "name": "City Map",
    }));
    let heard = std::mem::take(&mut its.heard);
    assert!(
        !heard
            .iter()
            .any(|ev| ev["heard"] == "reply_to" && !ev["reply_to"].is_null()),
        "Ask on same artifact origin must not add a second chip: {heard:?}"
    );

    its.bench.actor.board.index.beneath(|index| {
        if let Some(listed) = index.threads.get_mut(&thread) {
            listed.summary.expired_at_ms = Some(1);
        }
    });
    its.ask(json!({
        "ask": "artifact_compose",
        "thread": thread,
        "artifact": art,
        "name": "City Map",
    }));
    let heard = std::mem::take(&mut its.heard);
    assert!(
        heard.iter().any(|ev| ev["heard"] == "start_over"),
        "expired thread Ask must fall back to start_over: {heard:?}"
    );
    assert!(
        heard.iter().any(|ev| {
            ev["heard"] == "replace_draft"
                && ev["key"] == "new"
                && ev["focus"] == true
                && ev["text"].as_str().is_some_and(|s| s.contains("City Map"))
        }),
        "expired thread Ask must prefill mention into New thread with focus: true: {heard:?}"
    );

    let missing_owner_art = ArtifactId::made_at(78);
    add_artifact(
        &mut its.bench,
        missing_owner_art,
        "Orphan Board",
        ThreadId::made_at(999),
    );
    its.ask(json!({
        "ask": "artifact_compose",
        "artifact": missing_owner_art,
        "name": "Orphan Board",
        "text": "Run daily sync",
    }));
    let heard = std::mem::take(&mut its.heard);
    let confirm = heard
        .iter()
        .find(|ev| ev["heard"] == "confirm_artifact_action")
        .expect("unrelated New-thread draft must ask confirmation");
    assert_eq!(
        confirm["question"],
        meh_client::artifact_compose::REPLACE_NEW_DRAFT_QUESTION
    );
    assert_eq!(confirm["button"], "Replace");
    let number = confirm["number"].as_u64().unwrap();

    its.ask(json!({
        "ask": "answer_artifact_confirmation",
        "number": number,
        "yes": true,
    }));
    let heard = std::mem::take(&mut its.heard);
    assert!(
        heard.iter().any(|ev| {
            ev["heard"] == "replace_draft"
                && ev["key"] == "new"
                && ev["text"] == "Run daily sync"
                && ev["focus"] == true
        }),
        "confirming Replace must replace New-thread draft with focus: true: {heard:?}"
    );
    assert!(
        heard.iter().any(|ev| ev["heard"] == "start_over"),
        "confirming Replace must navigate to start_over: {heard:?}"
    );
    assert!(
        its.bench.actor.board.drafts().needs_project(),
        "Global artifact NewThread(None) prefill must set needs_project"
    );
}

#[test]
fn rename_artifact_validates_checks_permission_and_refreshes_open_panel() {
    use meh_link::api::{
        Endpoint as _,
        artifacts::{ManageArtifact, ManageArtifactAction},
    };

    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(79);
    add_artifact(&mut its.bench, art, "City Map", thread);

    its.ask(json!({
        "ask": "open_artifact",
        "thread": thread,
        "artifact": art,
    }));
    its.heard.clear();

    let sent_manage = |says: &Says| -> Vec<Value> {
        says.asked_for()
            .into_iter()
            .filter(|(name, _)| *name == ManageArtifact::NAME)
            .map(|(_, body)| body)
            .collect()
    };

    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "name": "   "},
    }));
    let heard = std::mem::take(&mut its.heard);
    assert!(
        heard.iter().any(|ev| ev["heard"] == "toasts"),
        "empty rename must toast an error: {heard:?}"
    );
    assert!(
        sent_manage(&its.says).is_empty(),
        "empty rename must not hit gateway"
    );

    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "name": "  City Map  "},
    }));
    assert!(sent_manage(&its.says).is_empty());

    let updated_summary = ArtifactSummary {
        id: art,
        kind: ArtifactKind::Widget,
        name: "Metro Map".to_owned(),
        icon: None,
        owner: thread,
        owner_device: None,
        ownership_generation: 0,
        latest_version: 1,
        state_rev: 0,
        state_schema_version: 1,
        has_errors: false,
        is_sandboxed: false,
        created_at_ms: 1,
        updated_at_ms: 10,
        archived_at_ms: Some(5),
    };
    its.says
        .will_say_to(ManageArtifact::NAME, Ok(json!(updated_summary)));
    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "name": "  Metro Map  "},
    }));

    let sent = meh_testing::blocks_until(|| sent_manage(&its.says), |sent| !sent.is_empty());
    assert_eq!(sent.len(), 1);
    let sent_req: ManageArtifact = serde_json::from_value(sent[0].clone()).unwrap();
    assert_eq!(sent_req.artifact, art);
    assert_eq!(
        sent_req.action,
        ManageArtifactAction::Rename {
            name: "Metro Map".to_owned(),
            icon: None,
            was: None,
        }
    );
    assert!(
        !its.heard
            .iter()
            .any(|ev| ev["heard"] == "toasts" && ev.to_string().contains("Archived ")),
        "renaming an archived artifact must not emit an Archived toast: {:?}",
        its.heard
    );

    its.heard.clear();
    its.bench.actor.told(Told::News(News::Artifact {
        artifact: art,
        summary: Some(Box::new(updated_summary)),
    }));
    its.draws();
    assert!(
        its.heard
            .iter()
            .any(|ev| ev["heard"] == "artifact" && ev["name"] == "Metro Map"),
        "News::Artifact rename must refresh open artifact snapshot: {:?}",
        its.heard
    );

    may_only(&mut its.bench, &["read"]);
    assert!(!its.bench.actor.can_operate());
    its.heard.clear();
    let _ = sent_manage(&its.says);
    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "name": "Blocked Name"},
    }));
    assert!(sent_manage(&its.says).is_empty());
    assert!(
        its.heard.iter().any(|ev| ev["heard"] == "toasts"),
        "read-only rename must toast an error"
    );
}

#[test]
fn a_phone_with_only_admin_access_deletes_an_artifact_and_changes_nothing_else() {
    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(80);
    add_artifact(&mut its.bench, art, "City Map", thread);
    its.ask(json!({"ask": "open_artifact", "thread": thread, "artifact": art}));
    may_only(&mut its.bench, &["read", "admin"]);
    let does = |what: &str| {
        let command = json!({"do": what});
        json!({"ask": "change_artifact", "artifact": art, "command": command})
    };
    let page = |its: &Shown| {
        let actor = &its.bench.actor;
        actor.artifact.snapshot_json(&actor.board)
    };
    let menu = page(&its)["menu"].to_string();
    assert!(menu.contains("Delete…"), "{menu}");
    assert!(!menu.contains("Archive"), "{menu}");
    its.ask(does("archive"));
    assert_eq!(page(&its)["archived"], false);
    its.ask(does("delete"));
    assert_eq!(page(&its)["deleted"], true);
}

#[test]
fn the_page_knows_what_it_was_told_about_a_pin() {
    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(80);
    add_artifact(&mut its.bench, art, "City Map", thread);
    its.ask(json!({"ask": "open_artifact", "thread": thread, "artifact": art}));
    let actor = &mut its.bench.actor;
    actor.run_artifact_command(art, crate::commands::ArtifactDoes::Pin { pinned: true });
    let menu = actor.artifact.snapshot_json(&actor.board)["menu"].to_string();
    assert!(menu.contains("Unpin"), "{menu}");
    assert!(
        !actor.artifact.sync_glances(&actor.board),
        "so that it's told again if this is refused"
    );
}

#[test]
fn an_artifact_the_phone_knows_nothing_of_yet_can_be_reloaded() {
    let mut its = shown();
    let art = ArtifactId::made_at(80);
    its.ask(json!({"ask": "open_artifact", "artifact": art}));
    let actor = &its.bench.actor;
    let menu = &actor.artifact.snapshot_json(&actor.board)["menu"];
    assert_eq!(menu[0][0]["name"], "Inspect");
    assert_eq!(
        menu[0][0]["action"]["groups"][1][0]["action"]["type"],
        "reload"
    );
    assert_eq!(menu.as_array().unwrap().len(), 1);
}

#[test]
fn an_artifact_goes_at_once_can_be_undone_and_comes_back_if_refused() {
    use meh_link::api::{
        Endpoint as _, ErrorCode,
        artifacts::{DeleteArtifact, ManageArtifact},
    };
    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(80);
    add_artifact(&mut its.bench, art, "City Map", thread);
    may_only(&mut its.bench, &["read", "operate", "admin"]);
    its.ask(json!({"ask": "open_artifact", "thread": thread, "artifact": art}));
    let does = |what: &str| {
        let command = json!({"do": what});
        json!({"ask": "change_artifact", "artifact": art, "command": command})
    };
    let page = |its: &Shown| {
        its.bench
            .actor
            .artifact
            .snapshot_json(&its.bench.actor.board)
    };
    let toast = |heard: &[Value]| {
        let all = heard.iter().rev().find(|ev| ev["heard"] == "toasts");
        all.unwrap()["toasts"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone()
    };

    let summary = json!(its.bench.actor.board.index.artifacts[&art]);
    for _ in ["archive", "restore"] {
        its.says
            .will_say_to(ManageArtifact::NAME, Ok(summary.clone()));
    }
    its.ask(does("archive"));
    assert_eq!(page(&its)["archived"], true);
    let archived = toast(&its.heard);
    assert_eq!(
        (&archived["what"], &archived["action"]),
        (&json!("Archived City Map"), &json!("Undo"))
    );
    its.ask(json!({"ask": "toast_action", "id": archived["id"]}));
    assert_eq!(page(&its)["archived"], false);
    assert_eq!(toast(&its.heard)["what"], "Restored artifact");

    its.says.will_say_to(
        DeleteArtifact::NAME,
        Err(ClientError::Refused {
            code: ErrorCode::Refused,
            message: "You need admin access".into(),
        }),
    );
    its.ask(does("delete"));
    assert_eq!(page(&its)["deleted"], true);
    let failed =
        its.until(|ev| ev["heard"] == "toasts" && ev.to_string().contains("Couldn't delete"));
    assert!(failed.to_string().contains("City Map"), "{failed}");
    assert_eq!(page(&its)["deleted"], false);

    its.says.will_say_to(ManageArtifact::NAME, Ok(summary));
    let actor = &mut its.bench.actor;
    actor.run_artifact_command(art, crate::commands::ArtifactDoes::Archive);
    assert!(
        !actor.artifact.sync_glances(&actor.board),
        "what the page was told is known, so that it's told again if this is refused"
    );
}

#[test]
fn the_menu_of_an_artifact_opens_its_space_and_moves_it() {
    let mut its = shown();
    let thread = its.thread;
    let space_id = meh_proto::id::SpaceId::made_at(55);
    let space_thread = meh_proto::id::ThreadId::made_at(56);
    its.bench.actor.board.index.beneath(|index| {
        let listed = &index.threads[&thread];
        let worker = listed.worker;
        let profile = listed.summary.profile;
        if let Some(proj) = listed.target.project() {
            index.state.projects.entry(proj).or_default();
        }
        index.state.spaces.insert(
            space_id,
            meh_link::shared::SpaceRef {
                name: "Test Space".into(),
                thread_id: Some(space_thread),
                group: None,
                linked_projects: Default::default(),
            },
        );
        index.spaces.insert(
            space_id,
            meh_link::api::SpaceSummary {
                thread_id: space_thread,
                owner_device_id: worker,
                name: "Meh Artifacts".into(),
                group: None,
                icon: None,
                linked_projects: Default::default(),
                inputs_rev: 0,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );
        index.threads.insert(
            space_thread,
            meh_link::api::Listed::new(
                worker,
                meh_proto::thread::ThreadTarget::Space(space_id),
                meh_testing::thread_summary("Meh Artifacts", profile, 1),
            ),
        );
    });

    let space_art = ArtifactId::made_at(82);
    add_artifact(&mut its.bench, space_art, "Roadmap", space_thread);
    its.heard.clear();
    its.ask(json!({"ask": "open_artifact", "artifact": space_art}));
    let space_snap = its
        .heard
        .iter()
        .rev()
        .find(|ev| ev["heard"] == "artifact" && ev["open"] == true)
        .expect("standalone space artifact snapshot");
    assert_eq!(space_snap["scope_label"], "Meh Artifacts");
    let opens = &space_snap["menu"][1][0];
    assert_eq!(opens["action"]["thread"], json!(space_thread));
    assert_eq!(opens["name"], "Open Meh Artifacts");
    let moves = &space_snap["menu"][1][1];
    assert_eq!(
        moves["action"],
        json!({"type": "move_to", "thread": thread}),
        "{moves}"
    );

    its.bench.actor.board.index.beneath(|index| {
        index.spaces.get_mut(&space_id).unwrap().deleting = true;
    });
    its.heard.clear();
    its.ask(json!({"ask": "open_artifact", "artifact": space_art}));
    let deleting_snap = its
        .heard
        .iter()
        .rev()
        .find(|ev| ev["heard"] == "artifact" && ev["open"] == true)
        .expect("deleting space artifact snapshot");
    let menu = deleting_snap["menu"].to_string();
    assert!(!menu.contains("Open Meh Artifacts"), "{menu}");
}

#[test]
fn an_artifact_of_a_kind_this_app_doesnt_know_asks_for_an_update() {
    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(78);
    add_artifact(&mut its.bench, art, "Hologram", thread);
    let actor = &mut its.bench.actor;
    actor.open_artifact(Some(thread), art);
    let mut summary = actor.board.index.artifacts[&art].clone();
    summary.kind = ArtifactKind::Unknown;
    let reply = json!({
        "summary": summary,
        "version": {
            "version": 1, "files": {}, "state_schema_version": 1, "created_at_ms": 1,
        },
        "state": {},
    });
    let reply = serde_json::from_value(reply).unwrap();
    let generation = actor.artifact.generation();
    actor.finish_artifact_read(generation, DeviceId::made_at(1), art, Ok(reply));
    let shown = actor.artifact.snapshot_json(&actor.board);
    assert_eq!(shown["error"], "Update meh to see this.", "{shown}");
    assert_eq!(actor.artifact.loaded_version(), None);
}

#[test]
fn sidebar_artifact_overflow_toggles_inline_and_opens_thread_artifacts_sheet() {
    let mut its = shown();
    let thread = its.thread;
    for i in 0..7u64 {
        add_artifact(
            &mut its.bench,
            ArtifactId::made_at(400 + i),
            &format!("Chart {i}"),
            thread,
        );
    }
    its.bench.actor.dirty = true;
    its.draws();

    let find_row = |heard: &[Value]| -> Value {
        let view = heard
            .iter()
            .rev()
            .find(|ev| ev["heard"] == "view")
            .expect("view event");
        view["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["rows"].as_array().unwrap())
            .find(|r| r["thread"] == thread.to_string())
            .expect("thread row")
            .clone()
    };

    let row = find_row(&its.heard);
    assert_eq!(row["artifacts"].as_array().unwrap().len(), 5);
    assert_eq!(
        row["artifact_overflow"],
        json!({"type": "show_more", "count": 2})
    );

    its.heard.clear();
    its.ask(json!({"ask": "toggle_thread_artifacts_all", "thread": thread}));
    let row = find_row(&its.heard);
    assert_eq!(row["artifacts"].as_array().unwrap().len(), 7);
    assert_eq!(row["artifact_overflow"], json!({"type": "show_less"}));

    its.ask(json!({"ask": "toggle_thread_artifacts", "thread": thread}));
    its.heard.clear();
    its.ask(json!({"ask": "toggle_thread_artifacts", "thread": thread}));
    let row = find_row(&its.heard);
    assert_eq!(row["artifacts"].as_array().unwrap().len(), 5);
    assert_eq!(
        row["artifact_overflow"],
        json!({"type": "show_more", "count": 2})
    );

    for i in 7..10u64 {
        add_artifact(
            &mut its.bench,
            ArtifactId::made_at(400 + i),
            &format!("Chart {i}"),
            thread,
        );
    }
    let archived_id = ArtifactId::made_at(499);
    add_artifact(&mut its.bench, archived_id, "Archived Chart", thread);
    its.bench
        .actor
        .board
        .index
        .beneath(|idx| idx.artifacts.get_mut(&archived_id).unwrap().archived_at_ms = Some(10));
    its.heard.clear();
    its.bench.actor.dirty = true;
    its.draws();
    let row = find_row(&its.heard);
    assert_eq!(row["artifacts"].as_array().unwrap().len(), 5);
    assert_eq!(
        row["artifact_overflow"],
        json!({"type": "show_all", "total": 10})
    );

    its.heard.clear();
    its.ask(json!({"ask": "open_thread_artifacts", "thread": thread}));
    let sheet = its
        .heard
        .iter()
        .rev()
        .find(|ev| ev["heard"] == "thread_artifacts")
        .expect("thread_artifacts event");
    assert_eq!(sheet["thread"], thread.to_string());
    let items = sheet["artifacts"].as_array().unwrap();
    assert_eq!(items.len(), 11);
    assert_eq!(
        items.iter().filter(|it| it["is_archived"] == true).count(),
        1
    );

    its.ask(json!({"ask": "close_thread_artifacts"}));
    its.heard.clear();
    its.bench.actor.dirty = true;
    its.draws();
    assert!(
        !its.heard.iter().any(|ev| ev["heard"] == "thread_artifacts"),
        "closed sheet must not emit updates"
    );
}

#[test]
fn artifact_settings_updates_icon_resets_and_preserves_custom_icon() {
    use meh_link::api::{
        Endpoint as _,
        artifacts::{ManageArtifact, ManageArtifactAction},
    };

    let mut its = shown();
    let thread = its.thread;
    let art = ArtifactId::made_at(512);
    add_artifact(&mut its.bench, art, "Launch Board", thread);
    its.bench
        .actor
        .board
        .index
        .beneath(|idx| idx.artifacts.get_mut(&art).unwrap().icon = Some("table".to_owned()));
    its.ask(json!({"ask": "open_artifact", "thread": thread, "artifact": art}));
    let menu = its
        .bench
        .actor
        .artifact
        .snapshot_json(&its.bench.actor.board)["menu"]
        .to_string();
    assert!(menu.contains("\"Rename\""), "{menu}");
    assert!(menu.contains("\"Settings\""), "{menu}");

    let sent_manage = |says: &Says| -> Vec<ManageArtifact> {
        says.asked_for()
            .into_iter()
            .filter(|(name, _)| *name == ManageArtifact::NAME)
            .map(|(_, body)| serde_json::from_value(body).unwrap())
            .collect()
    };

    let base_summary = its.bench.actor.board.index.artifacts[&art].clone();
    let step1_summary = ArtifactSummary {
        name: "Ops Board".to_owned(),
        ..base_summary.clone()
    };
    let step2_summary = ArtifactSummary {
        name: "Live Board".to_owned(),
        icon: Some("rocket".to_owned()),
        ..step1_summary.clone()
    };
    let step3_summary = ArtifactSummary {
        icon: None,
        ..step2_summary.clone()
    };

    let drain_happened = |its: &mut Shown| {
        let next = its
            .bench
            ._runtime
            .block_on(meh_testing::soon(its.bench.happened.recv()))
            .expect("happened event");
        its.bench.actor.happened(next);
        its.draws();
    };

    its.says
        .will_say_to(ManageArtifact::NAME, Ok(json!(step1_summary)));
    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "name": "Ops Board"},
    }));
    let sent = meh_testing::blocks_until(|| sent_manage(&its.says), |sent| !sent.is_empty());
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0],
        ManageArtifact {
            artifact: art,
            action: ManageArtifactAction::Rename {
                name: "Ops Board".to_owned(),
                icon: None,
                was: None,
            },
        }
    );
    drain_happened(&mut its);
    its.bench.actor.board.hears(meh_link::api::News::Artifact {
        artifact: art,
        summary: Some(Box::new(step1_summary.clone())),
    });
    assert_eq!(
        its.bench.actor.board.index.artifacts[&art].icon.as_deref(),
        Some("table")
    );

    let concurrent_summary = ArtifactSummary {
        name: "Live Board".to_owned(),
        ..step1_summary.clone()
    };
    its.bench.actor.board.hears(meh_link::api::News::Artifact {
        artifact: art,
        summary: Some(Box::new(concurrent_summary)),
    });
    its.says
        .will_say_to(ManageArtifact::NAME, Ok(json!(step2_summary)));
    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "icon": "rocket"},
    }));
    let sent = meh_testing::blocks_until(|| sent_manage(&its.says), |sent| !sent.is_empty());
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0],
        ManageArtifact {
            artifact: art,
            action: ManageArtifactAction::Rename {
                name: "Live Board".to_owned(),
                icon: Some(Some("rocket".to_owned())),
                was: None,
            },
        }
    );
    drain_happened(&mut its);
    assert_eq!(
        its.bench.actor.board.index.artifacts[&art].name,
        "Live Board"
    );
    assert_eq!(
        its.bench.actor.board.index.artifacts[&art].icon.as_deref(),
        Some("rocket")
    );

    its.says
        .will_say_to(ManageArtifact::NAME, Ok(json!(step3_summary)));
    its.ask(json!({
        "ask": "change_artifact",
        "artifact": art,
        "command": {"do": "rename", "icon": null},
    }));
    let sent = meh_testing::blocks_until(|| sent_manage(&its.says), |sent| !sent.is_empty());
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0],
        ManageArtifact {
            artifact: art,
            action: ManageArtifactAction::Rename {
                name: "Live Board".to_owned(),
                icon: Some(None),
                was: None,
            },
        }
    );
    drain_happened(&mut its);
    assert_eq!(its.bench.actor.board.index.artifacts[&art].icon, None);
}
