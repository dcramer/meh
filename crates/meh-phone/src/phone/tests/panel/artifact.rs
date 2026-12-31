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
