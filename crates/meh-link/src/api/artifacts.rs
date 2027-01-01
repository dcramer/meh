use super::{
    Index,
    endpoint::{Live, endpoint},
};
use crate::{
    pairing::Bytes,
    shared::{
        State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactKind, ArtifactManifest, ArtifactSummary, ArtifactVersion,
        FileEdit, MAX_ARTIFACT_MESSAGE_BYTES, MAX_BUNDLE_BYTES, MAX_STATE_BYTES, StateMutation,
        StateMutationOutcome, StateOp,
    },
    id::{ArtifactId, MessageId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Artifacts = BTreeMap<ArtifactId, ArtifactSummary>;

const MAX_STATE_BODY: usize = MAX_STATE_BYTES + 64 * 1024;
const MAX_DIAGNOSTIC_BODY: usize = 32 * 1024;
const MAX_MANAGE_BODY: usize = 32 * 1024;
pub const MAX_ARTIFACT_UPLOAD_BODY: usize = MAX_BUNDLE_BYTES / 3 * 4 + MAX_STATE_BYTES + 128 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListArtifacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl ListArtifacts {
    pub fn for_owner(owner: ThreadId) -> Self {
        Self {
            owner: Some(owner),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListArtifactsReply {
    pub artifacts: Vec<ArtifactSummary>,
}

endpoint!(ListArtifacts: GET "/v2/artifacts" (), Read => ListArtifactsReply);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadArtifact {
    pub artifact: ArtifactId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_state_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub known_hashes: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadArtifactReply {
    pub summary: ArtifactSummary,
    pub version: ArtifactVersion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_state: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blobs: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<ArtifactDiagnostic>,
}

endpoint!(ReadArtifact: POST "/v2/artifacts/{artifact}/read" (artifact), Read => ReadArtifactReply {
    const MOST: usize = 64 * 1024;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListArtifactVersions {
    pub artifact: ArtifactId,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListArtifactVersionsReply {
    pub versions: Vec<ArtifactVersion>,
}

endpoint!(ListArtifactVersions: GET "/v2/artifacts/{artifact}/versions" (artifact), Read => ListArtifactVersionsReply);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MutateArtifactState {
    pub artifact: ArtifactId,
    #[serde(flatten)]
    pub mutation: StateMutation,
}

endpoint!(MutateArtifactState: POST "/v2/artifacts/{artifact}/state" (artifact), Operate => StateMutationOutcome {
    const MOST: usize = MAX_STATE_BODY;
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ArtifactEvent {
    Snapshot {
        summary: ArtifactSummary,
        state: Value,
        diagnostics: Vec<ArtifactDiagnostic>,
    },
    StateUpdated {
        state_rev: u64,
        state_schema_version: u32,
        state: Value,
    },
    VersionUpdated {
        summary: ArtifactSummary,
    },
    Diagnostic {
        diagnostic: ArtifactDiagnostic,
    },
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowArtifact {
    pub artifact: ArtifactId,
}

endpoint!(FollowArtifact: GET "/v2/artifacts/{artifact}/events" (artifact), Read => Live<ArtifactEvent>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ArtifactDisposition {
    Delete,
    Move { target: ThreadId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ManageArtifactAction {
    Move {
        thread: ThreadId,
        #[serde(default)]
        expected_generation: u64,
    },
    Archive,
    RestoreArchived,
    RestoreVersion {
        version: u64,
        expected_version: u64,
    },
    RestoreCheckpoint {
        version: u64,
        expected_version: u64,
        expected_state_rev: u64,
    },
    Rename {
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "meh_proto::compat_serde::double_option"
        )]
        icon: Option<Option<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManageArtifact {
    pub artifact: ArtifactId,
    #[serde(flatten)]
    pub action: ManageArtifactAction,
}

endpoint!(ManageArtifact: POST "/v2/artifacts/{artifact}/manage" (artifact), Operate => ArtifactSummary {
    const MOST: usize = MAX_MANAGE_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteArtifact {
    pub artifact: ArtifactId,
}

endpoint!(DeleteArtifact: DELETE "/v2/artifacts/{artifact}" (artifact), Admin => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinArtifact {
    pub artifact: ArtifactId,
    pub pinned: bool,
}

endpoint!(PinArtifact: PUT "/v2/artifacts/{artifact}/pinned" (artifact), Operate => ());

impl Setting for PinArtifact {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if self.pinned {
            state.artifacts_pinned.insert(self.artifact, true);
        } else {
            state.artifacts_pinned.remove(&self.artifact);
        }
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        let did = if self.pinned { "pinned" } else { "unpinned" };
        format!("{did} artifact {}", self.artifact)
    }
}

pub const MAX_ROOT_DEPTH: usize = 64;

pub fn resolve_root(
    thread: ThreadId,
    mut parent_of: impl FnMut(ThreadId) -> Option<ThreadId>,
    mut unpromoted_space_thread: impl FnMut(ThreadId) -> Option<ThreadId>,
) -> ThreadId {
    let mut cur = thread;
    let mut seen = BTreeSet::new();
    for _ in 0..MAX_ROOT_DEPTH {
        if !seen.insert(cur) {
            break;
        }
        if let Some(space_thread) = unpromoted_space_thread(cur) {
            return space_thread;
        }
        match parent_of(cur) {
            Some(parent) => cur = parent,
            None => break,
        }
    }
    cur
}

pub fn root_of(index: &Index, thread: ThreadId) -> ThreadId {
    resolve_root(
        thread,
        |id| {
            let parent = index.threads.get(&id)?.summary.parent?;
            let parent_is_live =
                index.threads.contains_key(&parent) || space_for_owner(index, parent).is_some();
            parent_is_live.then_some(parent)
        },
        |id| {
            let auto = index.threads.get(&id)?.automation?;
            if auto.promoted {
                return None;
            }
            let space = auto.owner.space()?;
            index
                .spaces
                .get(&space)
                .filter(|summary| !summary.deleting)
                .map(|summary| summary.thread_id)
        },
    )
}

pub fn is_eligible_move_root(index: &Index, target: ThreadId) -> bool {
    if root_of(index, target) != target {
        return false;
    }
    if let Some(space_id) = space_for_owner(index, target) {
        if !index.spaces.get(&space_id).is_some_and(|s| !s.deleting) {
            return false;
        }
        return index.threads.get(&target).is_none_or(|listed| {
            listed.summary.archived.is_none() && !listed.summary.has_expired()
        });
    }
    let Some(listed) = index.threads.get(&target) else {
        return false;
    };
    listed.target.space().is_none()
        && listed.summary.archived.is_none()
        && !listed.summary.has_expired()
        && !listed.is_hidden_automation()
}

pub fn same_artifact_family(index: &Index, a: ThreadId, b: ThreadId) -> bool {
    let ra = root_of(index, a);
    let rb = root_of(index, b);
    if ra == rb {
        return true;
    }
    let auto_a = index.threads.get(&ra).and_then(|t| t.automation);
    let auto_b = index.threads.get(&rb).and_then(|t| t.automation);
    match (auto_a, auto_b) {
        (Some(aa), Some(ab)) => {
            aa.id == ab.id && aa.owner.space().is_none() && ab.owner.space().is_none()
        }
        _ => false,
    }
}

pub fn owner_target(index: &Index, owner: ThreadId) -> Option<ThreadTarget> {
    if let Some((&space_id, summary)) = index.spaces.iter().find(|(_, s)| s.thread_id == owner) {
        return (!summary.deleting).then_some(ThreadTarget::Space(space_id));
    }
    let listed = index.threads.get(&owner)?;
    if let ThreadTarget::Space(space_id) = listed.target
        && !index
            .spaces
            .get(&space_id)
            .is_some_and(|summary| !summary.deleting)
    {
        return None;
    }
    Some(listed.target)
}

pub fn space_for_owner(index: &Index, owner: ThreadId) -> Option<SpaceId> {
    index
        .spaces
        .iter()
        .find(|(_, s)| !s.deleting && s.thread_id == owner)
        .map(|(&id, _)| id)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportArtifactDiagnostic {
    pub artifact: ArtifactId,
    pub version: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

endpoint!(ReportArtifactDiagnostic: POST "/v2/artifacts/{artifact}/diagnostics" (artifact), Operate => () {
    const MOST: usize = MAX_DIAGNOSTIC_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendArtifactMessage {
    pub artifact: ArtifactId,
    pub thread: ThreadId,
    pub id: MessageId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
}

endpoint!(SendArtifactMessage: POST "/v2/artifacts/{artifact}/messages" (artifact), Operate => () {
    const MOST: usize = MAX_ARTIFACT_MESSAGE_BYTES + 4 * 1024;
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreateArtifactRequest {
    pub thread: ThreadId,
    pub kind: ArtifactKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub files: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateArtifactReply {
    pub summary: ArtifactSummary,
    pub files: ArtifactManifest,
    #[serde(default = "default_true")]
    pub created: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactsThere {
    #[serde(rename = "hosts_artifacts", skip_serializing_if = "std::ops::Not::not")]
    pub is_supported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactLocation {
    pub owner: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveArtifactTarget {
    pub owner: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceId>,
    #[serde(default)]
    pub target_sandboxed: bool,
    #[serde(default)]
    pub allow_archived: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ArtifactBlobSelection {
    #[default]
    None,
    Missing {
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        known_hashes: BTreeSet<String>,
    },
    Paths {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerArtifactEdited {
    pub reply: EditArtifactReply,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerArtifactData {
    pub summary: ArtifactSummary,
    pub version: ArtifactVersion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_state: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blobs: BTreeMap<String, Bytes>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerArtifactStateMutated {
    pub outcome: StateMutationOutcome,
    pub summary: ArtifactSummary,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerArtifactManaged {
    pub summary: ArtifactSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_state: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArtifactReport {
    pub summary: ArtifactSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditArtifactRequest {
    pub thread: ThreadId,
    pub artifact: ArtifactId,
    pub expected_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_state_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<FileEdit>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub put_files: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delete_files: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replace_files: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_folder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_state_schema_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_ops: Vec<StateOp>,
    #[serde(default)]
    pub save_checkpoint: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditArtifactReply {
    pub summary: ArtifactSummary,
    pub files: ArtifactManifest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReadArtifactRequest {
    pub thread: ThreadId,
    pub artifact: ArtifactId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_files: Vec<String>,
    #[serde(default)]
    pub include_state: bool,
    #[serde(default)]
    pub include_diagnostics: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerReadArtifactReply {
    pub summary: ArtifactSummary,
    pub version: ArtifactVersion,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<ArtifactDiagnostic>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerMutateArtifactStateRequest {
    pub thread: ThreadId,
    pub artifact: ArtifactId,
    #[serde(flatten)]
    pub mutation: StateMutation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerListArtifactsRequest {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerManageArtifactRequest {
    pub thread: ThreadId,
    pub artifact: ArtifactId,
    #[serde(flatten)]
    pub action: ManageArtifactAction,
}

pub const MAX_EVAL_SCRIPT_BYTES: usize = 32 * 1024;
pub const MAX_EVAL_RESULT_BYTES: usize = 64 * 1024;
pub const MAX_EVAL_SCREENSHOT_BYTES: usize = 512 * 1024;
pub const MAX_EVAL_SCREENSHOT_BASE64_BYTES: usize = 720 * 1024;
pub const DEFAULT_EVAL_TIMEOUT_MS: u64 = 5_000;
pub const MAX_EVAL_TIMEOUT_MS: u64 = 15_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ArtifactInspectEvent {
    EvalPending {
        eval_id: String,
        deadline_ms: u64,
        #[serde(default)]
        remaining_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_name: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectArtifact {
    pub artifact: ArtifactId,
    pub frame_id: String,
    pub version: u64,
    #[serde(default)]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadId>,
    #[serde(default)]
    pub eval_allowed: bool,
    #[serde(default)]
    pub seq: u64,
}

endpoint!(InspectArtifact: GET "/v2/artifacts/{artifact}/inspect" (artifact), Operate => Live<ArtifactInspectEvent>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateArtifactFrame {
    pub artifact: ArtifactId,
    pub frame_id: String,
    pub seq: u64,
    pub version: u64,
    pub visible: bool,
    pub eval_allowed: bool,
}

endpoint!(UpdateArtifactFrame: POST "/v2/artifacts/{artifact}/frames/{frame_id}" (artifact, frame_id), Operate => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimArtifactEval {
    pub artifact: ArtifactId,
    pub eval_id: String,
    pub frame_id: String,
    pub version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimArtifactEvalReply {
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub screenshot: bool,
    pub deadline_ms: u64,
    #[serde(default)]
    pub remaining_ms: u64,
}

endpoint!(ClaimArtifactEval: POST "/v2/artifacts/{artifact}/eval/{eval_id}/claim" (artifact, eval_id), Operate => ClaimArtifactEvalReply);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ClientEvalReply {
    Ok {
        value: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screenshot_png_base64: Option<String>,
    },
    Error {
        message: String,
    },
    Indeterminate {
        reason: String,
    },
    StoppedByUser,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReplyArtifactEval {
    pub artifact: ArtifactId,
    pub eval_id: String,
    pub frame_id: String,
    #[serde(flatten)]
    pub reply: ClientEvalReply,
}

endpoint!(ReplyArtifactEval: POST "/v2/artifacts/{artifact}/eval/{eval_id}/reply" (artifact, eval_id), Operate => () {
    const MOST: usize = MAX_EVAL_RESULT_BYTES + MAX_EVAL_SCREENSHOT_BASE64_BYTES + 32 * 1024;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerEvalArtifactRequest {
    pub thread: ThreadId,
    pub artifact: ArtifactId,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub screenshot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EvalArtifactOutcome {
    Ok {
        frame_id: String,
        device_name: String,
        value: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screenshot_png_base64: Option<String>,
    },
    Error {
        frame_id: String,
        device_name: String,
        message: String,
    },
    Indeterminate {
        frame_id: String,
        reason: String,
    },
    NoVisibleFrame {
        reason: String,
    },
    FrameOutdated {
        frame_id: String,
        frame_version: u64,
        current_version: u64,
    },
    Busy {
        frame_id: String,
    },
    StoppedByUser {
        frame_id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::endpoint;

    #[test]
    fn list_artifacts_owner_query_round_trips_through_get_codec() {
        let thread = ThreadId::made_at(42);
        let req = ListArtifacts::for_owner(thread);
        let written = endpoint::write(&req).unwrap();
        assert!(written.path.starts_with("/v2/artifacts?"));
        assert!(written.body.is_none());
        let query = written.path.split_once('?').unwrap().1;
        let decoded: ListArtifacts = endpoint::read(&[], query, &[]).unwrap();
        assert_eq!(decoded, req);
    }

    #[test]
    fn an_artifact_this_version_cant_read_is_left_out_and_the_others_arrive() {
        let [known, newer, unreadable] = [1, 2, 3].map(ArtifactId::made_at);
        let artifact = |id: ArtifactId, kind: &str| {
            serde_json::json!({
                "id": id, "kind": kind, "owner": ThreadId::made_at(1),
                "name": "Board", "latest_version": 1, "state_schema_version": 1, "state_rev": 0,
                "created_at_ms": 1, "updated_at_ms": 1, "from_a_newer_version": [1],
            })
        };
        let mut broken = artifact(unreadable, "widget");
        broken["owner"] = serde_json::json!({"team": 1});
        let report = serde_json::json!({
            "report": "artifacts",
            "artifacts": [artifact(known, "widget"), broken, artifact(newer, "hologram")],
        });
        let report: crate::api::Report = serde_json::from_value(report).unwrap();
        let crate::api::Report::Artifacts {
            artifacts,
            ids: None,
        } = report
        else {
            panic!("{report:?}");
        };
        let read: Vec<_> = artifacts.iter().map(|its| (its.id, its.kind)).collect();
        let expected = [
            (known, ArtifactKind::Widget),
            (newer, ArtifactKind::Unknown),
        ];
        assert_eq!(read, expected);
    }

    #[test]
    fn a_device_with_the_unreleased_messages_needs_an_update_first() {
        let before = serde_json::json!({
            "device_artifacts": true, "generation": 3, "ids": [ArtifactId::made_at(1)],
        });
        let there: ArtifactsThere = serde_json::from_value(before).unwrap();
        assert!(!there.is_supported);
    }

    #[test]
    fn resolve_root_breaks_cycles_and_honors_unpromoted_space_override() {
        let a = ThreadId::made_at(1);
        let b = ThreadId::made_at(2);
        let space_thread = ThreadId::made_at(3);
        let r = resolve_root(
            a,
            |id| {
                if id == a {
                    Some(b)
                } else if id == b {
                    Some(a)
                } else {
                    None
                }
            },
            |_| None,
        );
        assert_eq!(r, a);
        let r2 = resolve_root(
            a,
            |id| (id == a).then_some(b),
            |id| (id == b).then_some(space_thread),
        );
        assert_eq!(r2, space_thread);
    }

    #[test]
    fn root_of_stops_at_live_thread_when_parent_is_missing() {
        let missing_parent = ThreadId::made_at(10);
        let child = ThreadId::made_at(11);
        let mut index = Index::default();
        let mut s =
            meh_testing::thread_summary("Stranded child", meh_proto::id::ProfileId::made_at(1), 1);
        s.parent = Some(missing_parent);
        index.threads.insert(
            child,
            crate::api::Listed::new(
                meh_proto::id::DeviceId::made_at(1),
                meh_proto::id::ProjectId::made_at(1),
                s,
            ),
        );
        assert_eq!(root_of(&index, child), child);
        assert!(is_eligible_move_root(&index, child));
    }

    #[test]
    fn rename_action_distinguishes_omitted_icon_from_explicit_null() {
        let omitted: ManageArtifactAction =
            serde_json::from_str(r#"{"action":"rename","name":"A"}"#).unwrap();
        assert_eq!(
            omitted,
            ManageArtifactAction::Rename {
                name: "A".into(),
                icon: None,
                was: None,
            }
        );

        let cleared: ManageArtifactAction =
            serde_json::from_str(r#"{"action":"rename","name":"A","icon":null}"#).unwrap();
        assert_eq!(
            cleared,
            ManageArtifactAction::Rename {
                name: "A".into(),
                icon: Some(None),
                was: None,
            }
        );
        let round_tripped: ManageArtifactAction =
            serde_json::from_str(&serde_json::to_string(&cleared).unwrap()).unwrap();
        assert_eq!(round_tripped, cleared);

        let set: ManageArtifactAction =
            serde_json::from_str(r#"{"action":"rename","name":"A","icon":"chart"}"#).unwrap();
        assert_eq!(
            set,
            ManageArtifactAction::Rename {
                name: "A".into(),
                icon: Some(Some("chart".into())),
                was: None,
            }
        );
    }

    #[test]
    fn inspect_and_reply_eval_endpoints_round_trip() {
        let artifact = ArtifactId::made_at(9);
        let inspect = InspectArtifact {
            artifact,
            frame_id: "frame_1".to_owned(),
            version: 3,
            visible: true,
            thread: Some(ThreadId::made_at(7)),
            eval_allowed: true,
            seq: 5,
        };
        let written = endpoint::write(&inspect).unwrap();
        let query = written.path.split_once('?').unwrap().1;
        let decoded: InspectArtifact =
            endpoint::read(&[("artifact".into(), artifact.to_string())], query, &[]).unwrap();
        assert_eq!(decoded, inspect);

        let reply = ReplyArtifactEval {
            artifact,
            eval_id: "eval-1".to_owned(),
            frame_id: "frame_1".to_owned(),
            reply: ClientEvalReply::Ok {
                value: serde_json::json!({"ok": true}),
                screenshot_png_base64: Some("iVBORw0KGgo=".to_owned()),
            },
        };
        let written = endpoint::write(&reply).unwrap();
        let decoded: ReplyArtifactEval = endpoint::read(
            &[
                ("artifact".into(), artifact.to_string()),
                ("eval_id".into(), "eval-1".into()),
            ],
            "",
            written.body.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(decoded, reply);
    }
}
