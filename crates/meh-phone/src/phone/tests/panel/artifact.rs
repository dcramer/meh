use super::*;
use meh_proto::{
    artifact::{ArtifactKind, ArtifactScope, ArtifactSummary},
    id::ArtifactId,
};

fn add_artifact(bench: &mut Bench, id: ArtifactId, name: &str, scope: ArtifactScope) {
    let summary = ArtifactSummary {
        id,
        kind: ArtifactKind::Widget,
        name: name.to_owned(),
        icon: None,
        scope,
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
    add_artifact(
        &mut its.bench,
        art,
        "City Map",
        ArtifactScope::Thread(thread),
    );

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

    let global_art = ArtifactId::made_at(78);
    add_artifact(
        &mut its.bench,
        global_art,
        "Global Board",
        ArtifactScope::Global,
    );
    its.ask(json!({
        "ask": "artifact_compose",
        "artifact": global_art,
        "name": "Global Board",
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
    add_artifact(
        &mut its.bench,
        art,
        "City Map",
        ArtifactScope::Thread(thread),
    );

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
        "ask": "rename_artifact",
        "artifact": art,
        "name": "   ",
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
        "ask": "rename_artifact",
        "artifact": art,
        "name": "  City Map  ",
    }));
    assert!(sent_manage(&its.says).is_empty());

    let updated_summary = ArtifactSummary {
        id: art,
        kind: ArtifactKind::Widget,
        name: "Metro Map".to_owned(),
        icon: None,
        scope: ArtifactScope::Thread(thread),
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
        "ask": "rename_artifact",
        "artifact": art,
        "name": "  Metro Map  ",
    }));

    let _ = its.until(|ev| ev["heard"] == "artifact");
    let sent = sent_manage(&its.says);
    assert_eq!(sent.len(), 1);
    let sent_req: ManageArtifact = serde_json::from_value(sent[0].clone()).unwrap();
    assert_eq!(sent_req.artifact, art);
    assert_eq!(
        sent_req.action,
        ManageArtifactAction::Rename {
            name: "Metro Map".to_owned(),
            icon: None,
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

    let me = its.bench.actor.board.link.as_ref().unwrap().paired().device;
    its.bench.actor.board.index.beneath(|index| {
        let mut device = meh_link::shared::Device::new(
            "Phone".to_owned(),
            meh_link::pairing::DeviceKind::Phone,
            meh_link::keys::DeviceKey::generate().public(),
        );
        device.may = Some(std::collections::BTreeSet::from(["read".to_owned()]));
        index.state.devices.insert(me, device);
    });
    assert!(!its.bench.actor.can_operate());
    its.heard.clear();
    let _ = sent_manage(&its.says);
    its.ask(json!({
        "ask": "rename_artifact",
        "artifact": art,
        "name": "Blocked Name",
    }));
    assert!(sent_manage(&its.says).is_empty());
    assert!(
        its.heard.iter().any(|ev| ev["heard"] == "toasts"),
        "read-only rename must toast an error"
    );
}

#[test]
fn artifact_snapshot_omits_global_subtitle_and_exposes_move_targets_and_parent_thread() {
    let mut its = shown();
    let thread = its.thread;
    let space_id = meh_proto::id::SpaceId::made_at(55);
    let space_thread = meh_proto::id::ThreadId::made_at(56);
    its.bench.actor.board.index.beneath(|index| {
        let worker = index.threads[&thread].worker;
        let profile = index.threads[&thread].summary.profile;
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

    let global_art = ArtifactId::made_at(81);
    add_artifact(
        &mut its.bench,
        global_art,
        "How meh is doing",
        ArtifactScope::Global,
    );
    its.heard.clear();
    its.ask(json!({"ask": "open_artifact", "artifact": global_art}));
    let snap = its
        .heard
        .iter()
        .rev()
        .find(|ev| ev["heard"] == "artifact" && ev["open"] == true)
        .expect("standalone global artifact snapshot");
    assert_eq!(
        snap["scope_label"], "",
        "standalone Global must omit subtitle"
    );
    assert!(snap["parent_thread"].is_null());
    assert_eq!(snap["move_targets"].as_array().unwrap().len(), 0);

    its.heard.clear();
    its.ask(json!({"ask": "open_artifact", "thread": thread, "artifact": global_art}));
    let panel_snap = its
        .heard
        .iter()
        .rev()
        .find(|ev| ev["heard"] == "artifact" && ev["open"] == true)
        .expect("in-thread global artifact snapshot");
    assert_eq!(panel_snap["scope_label"], "Pages");
    assert!(panel_snap["parent_thread"].is_null());

    let space_art = ArtifactId::made_at(82);
    add_artifact(
        &mut its.bench,
        space_art,
        "Roadmap",
        ArtifactScope::Space(space_id),
    );
    its.heard.clear();
    its.ask(json!({"ask": "open_artifact", "artifact": space_art}));
    let space_snap = its
        .heard
        .iter()
        .rev()
        .find(|ev| ev["heard"] == "artifact" && ev["open"] == true)
        .expect("standalone space artifact snapshot");
    assert_eq!(space_snap["scope_label"], "Meh Artifacts");
    assert_eq!(space_snap["parent_thread"]["thread"], json!(space_thread));
    assert_eq!(space_snap["parent_thread"]["label"], "Open Meh Artifacts");
    let targets = space_snap["move_targets"].as_array().unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0]["name"], "Pages");
    assert_eq!(targets[0]["label"], "Move to Pages");
    assert_eq!(targets[0]["scope_kind"], "global");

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
    assert!(
        deleting_snap["parent_thread"].is_null(),
        "deleting Space must not expose Open <Space> parent_thread"
    );
}
