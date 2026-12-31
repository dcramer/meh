use meh_link::{api::artifacts::ReadArtifactReply, pairing::Bytes};
use meh_proto::{
    artifact::{ArtifactFileMeta, ArtifactKind, ArtifactSummary, ArtifactVersion, INDEX_HTML},
    content::Block,
    event::EventKind,
    id::{ArtifactId, ThreadId},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const BY: &str = "artifact";
const NAME: &str = "Session length explorer";
const PAGE: &str = r"<!doctype html>
<style>
body{margin:0;padding:24px;font:15px system-ui;display:flex;flex-direction:column;gap:12px}
input{width:100%}
</style>
<h1>Session length</h1>
<label>Minutes<input type=range min=5 max=120 value=60></label>
<p>12 people a day are signed out in the middle of their work.</p>";

pub(super) fn created(id: ArtifactId) -> EventKind {
    EventKind::Shown {
        content: vec![Block::ResourceLink {
            uri: format!("meh://artifact/{id}"),
            name: NAME.to_owned(),
            mime: Some("Created · Artifact · v1".to_owned()),
            bytes: None,
            resource: None,
        }],
        by: BY.to_owned(),
        title: None,
    }
}

pub(super) fn summary(thread: ThreadId, at: u64) -> ArtifactSummary {
    ArtifactSummary {
        id: ArtifactId::made_at(at),
        kind: ArtifactKind::Widget,
        owner: thread,
        owner_device: None,
        ownership_generation: 0,
        name: NAME.to_owned(),
        icon: None,
        latest_version: 1,
        state_schema_version: 1,
        state_rev: 0,
        has_errors: false,
        is_sandboxed: false,
        created_at_ms: at,
        updated_at_ms: at,
        archived_at_ms: None,
    }
}

pub(super) fn read(summary: ArtifactSummary) -> ReadArtifactReply {
    let hash: String = Sha256::digest(PAGE)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let page = ArtifactFileMeta {
        hash: hash.clone(),
        mime: "text/html; charset=utf-8".to_owned(),
        bytes: PAGE.len() as u64,
    };
    ReadArtifactReply {
        version: ArtifactVersion {
            version: 1,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), page)]),
            state_schema_version: 1,
            state_checkpoint_hash: None,
            note: None,
            created_at_ms: summary.created_at_ms,
        },
        summary,
        state: Some(json!({})),
        checkpoint_state: None,
        blobs: BTreeMap::from([(hash, Bytes(PAGE.as_bytes().to_vec()))]),
        diagnostics: vec![],
    }
}
