use super::{
    Index, ancestors,
    endpoint::{File, Live, endpoint},
};
use crate::{
    pairing::Bytes,
    shared::{
        State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{
    id::{LivingArtifactId, MessageId, ThreadId},
    living_artifact::{
        ArtifactDiagnostic, ArtifactManifest, FileEdit, LivingArtifactKind, LivingArtifactScope,
        LivingArtifactSummary, LivingArtifactVersion, MAX_ARTIFACT_MESSAGE_BYTES, MAX_BUNDLE_BYTES,
        MAX_STATE_BYTES, StateMutation, StateMutationOutcome, StateOp,
    },
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type LivingArtifacts = BTreeMap<LivingArtifactId, LivingArtifactSummary>;

const MAX_STATE_BODY: usize = MAX_STATE_BYTES + 64 * 1024;
const MAX_DIAGNOSTIC_BODY: usize = 32 * 1024;
const MAX_MANAGE_BODY: usize = 32 * 1024;
pub const MAX_ARTIFACT_UPLOAD_BODY: usize = MAX_BUNDLE_BYTES / 3 * 4 + MAX_STATE_BYTES + 128 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListLivingArtifacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_global_artifacts: bool,
}

impl ListLivingArtifacts {
    pub fn for_scope(scope: LivingArtifactScope) -> Self {
        Self {
            scope_kind: Some(scope.kind_str().to_owned()),
            scope_id: match scope {
                LivingArtifactScope::Global => None,
                other => Some(other.id_str()),
            },
            knows_global_artifacts: true,
            ..Self::default()
        }
    }

    pub fn resolved_scope(&self) -> Result<Option<LivingArtifactScope>, String> {
        match (self.scope_kind.as_deref(), self.scope_id.as_deref()) {
            (None, None) => Ok(None),
            (Some("global"), None | Some("")) => Ok(Some(LivingArtifactScope::Global)),
            (Some("global"), Some(_)) => Err("global scope does not take a scope_id".to_owned()),
            (Some(kind), Some(id)) => LivingArtifactScope::from_parts(kind, id).map(Some),
            _ => Err("scope_kind and scope_id must both be provided".to_owned()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListLivingArtifactsReply {
    pub artifacts: Vec<LivingArtifactSummary>,
}

endpoint!(ListLivingArtifacts: GET "/v2/living-artifacts" (), Read => ListLivingArtifactsReply);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadLivingArtifact {
    pub artifact: LivingArtifactId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_state_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub known_hashes: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadLivingArtifactReply {
    pub summary: LivingArtifactSummary,
    pub version: LivingArtifactVersion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_state: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blobs: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<ArtifactDiagnostic>,
}

endpoint!(ReadLivingArtifact: POST "/v2/living-artifacts/{artifact}/read" (artifact), Read => ReadLivingArtifactReply {
    const MOST: usize = 64 * 1024;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListLivingArtifactVersions {
    pub artifact: LivingArtifactId,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListLivingArtifactVersionsReply {
    pub versions: Vec<LivingArtifactVersion>,
}

endpoint!(ListLivingArtifactVersions: GET "/v2/living-artifacts/{artifact}/versions" (artifact), Read => ListLivingArtifactVersionsReply);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadLivingArtifactBlob {
    pub hash: String,
}

endpoint!(ReadLivingArtifactBlob: GET "/v2/living-artifacts/blobs/{hash}" (hash), Read => File);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MutateLivingArtifactState {
    pub artifact: LivingArtifactId,
    #[serde(flatten)]
    pub mutation: StateMutation,
}

endpoint!(MutateLivingArtifactState: POST "/v2/living-artifacts/{artifact}/state" (artifact), Operate => StateMutationOutcome {
    const MOST: usize = MAX_STATE_BODY;
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum LivingArtifactEvent {
    Snapshot {
        summary: LivingArtifactSummary,
        state: Value,
        diagnostics: Vec<ArtifactDiagnostic>,
    },
    StateUpdated {
        state_rev: u64,
        state_schema_version: u32,
        state: Value,
    },
    VersionUpdated {
        summary: LivingArtifactSummary,
    },
    Diagnostic {
        diagnostic: ArtifactDiagnostic,
    },
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowLivingArtifact {
    pub artifact: LivingArtifactId,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_global_artifacts: bool,
}

endpoint!(FollowLivingArtifact: GET "/v2/living-artifacts/{artifact}/events" (artifact), Read => Live<LivingArtifactEvent>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ManageArtifactAction {
    Promote {
        target: LivingArtifactScope,
    },
    Archive,
    RestoreArchived,
    RestoreVersion {
        version: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_version: Option<u64>,
    },
    RestoreCheckpoint {
        version: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_version: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_state_rev: Option<u64>,
    },
    Rename {
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "meh_proto::compat_serde::double_option"
        )]
        icon: Option<Option<String>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManageLivingArtifact {
    pub artifact: LivingArtifactId,
    #[serde(flatten)]
    pub action: ManageArtifactAction,
}

endpoint!(ManageLivingArtifact: POST "/v2/living-artifacts/{artifact}/manage" (artifact), Operate => LivingArtifactSummary {
    const MOST: usize = MAX_MANAGE_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteLivingArtifact {
    pub artifact: LivingArtifactId,
}

endpoint!(DeleteLivingArtifact: DELETE "/v2/living-artifacts/{artifact}" (artifact), Admin => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinLivingArtifact {
    pub artifact: LivingArtifactId,
    pub pinned: bool,
}

endpoint!(PinLivingArtifact: PUT "/v2/living-artifacts/{artifact}/pinned" (artifact), Operate => ());

impl Setting for PinLivingArtifact {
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

pub fn thread_artifact_scopes(index: &Index, thread: ThreadId) -> BTreeSet<LivingArtifactScope> {
    let mut scopes = BTreeSet::new();
    scopes.insert(LivingArtifactScope::Thread(thread));
    let Some(listed) = index.threads.get(&thread) else {
        return scopes;
    };
    match listed.target {
        ThreadTarget::Project(project) => {
            if index.state.projects.contains_key(&project) {
                scopes.insert(LivingArtifactScope::Project(project));
            }
        }
        ThreadTarget::Space(space) => {
            if let Some(summary) = index.spaces.get(&space)
                && !summary.deleting
            {
                scopes.insert(LivingArtifactScope::Space(space));
                for &project in &summary.linked_projects {
                    if index.state.projects.contains_key(&project) {
                        scopes.insert(LivingArtifactScope::Project(project));
                    }
                }
            }
        }
        ThreadTarget::Chat(_) => {}
    }
    let parent = |id| index.threads.get(&id)?.summary.parent;
    for ancestor in ancestors(thread, parent) {
        if let Some(anc) = index.threads.get(&ancestor)
            && let ThreadTarget::Space(space) = anc.target
            && index
                .spaces
                .get(&space)
                .is_some_and(|summary| !summary.deleting)
        {
            scopes.insert(LivingArtifactScope::Space(space));
        }
    }
    if let Some(ThreadTarget::Space(space)) = listed.automation.map(|its| its.owner)
        && index
            .spaces
            .get(&space)
            .is_some_and(|summary| !summary.deleting)
    {
        scopes.insert(LivingArtifactScope::Space(space));
    }
    scopes
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportLivingArtifactDiagnostic {
    pub artifact: LivingArtifactId,
    pub version: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

endpoint!(ReportLivingArtifactDiagnostic: POST "/v2/living-artifacts/{artifact}/diagnostics" (artifact), Operate => () {
    const MOST: usize = MAX_DIAGNOSTIC_BODY;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendArtifactMessage {
    pub artifact: LivingArtifactId,
    pub thread: ThreadId,
    pub id: MessageId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
}

endpoint!(SendArtifactMessage: POST "/v2/living-artifacts/{artifact}/messages" (artifact), Operate => () {
    const MOST: usize = MAX_ARTIFACT_MESSAGE_BYTES + 4 * 1024;
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreateLivingArtifactRequest {
    pub thread: ThreadId,
    pub scope: LivingArtifactScope,
    pub kind: LivingArtifactKind,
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
pub struct CreateLivingArtifactReply {
    pub summary: LivingArtifactSummary,
    pub files: ArtifactManifest,
    #[serde(default = "default_true")]
    pub created: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditLivingArtifactRequest {
    pub thread: ThreadId,
    pub artifact: LivingArtifactId,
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
pub struct EditLivingArtifactReply {
    pub summary: LivingArtifactSummary,
    pub files: ArtifactManifest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReadLivingArtifactRequest {
    pub thread: ThreadId,
    pub artifact: LivingArtifactId,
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
pub struct WorkerReadLivingArtifactReply {
    pub summary: LivingArtifactSummary,
    pub version: LivingArtifactVersion,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<ArtifactDiagnostic>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerMutateLivingArtifactStateRequest {
    pub thread: ThreadId,
    pub artifact: LivingArtifactId,
    #[serde(flatten)]
    pub mutation: StateMutation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerListLivingArtifactsRequest {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<LivingArtifactScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerManageLivingArtifactRequest {
    pub thread: ThreadId,
    pub artifact: LivingArtifactId,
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
pub struct InspectLivingArtifact {
    pub artifact: LivingArtifactId,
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

endpoint!(InspectLivingArtifact: GET "/v2/living-artifacts/{artifact}/inspect" (artifact), Operate => Live<ArtifactInspectEvent>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateArtifactFrame {
    pub artifact: LivingArtifactId,
    pub frame_id: String,
    pub seq: u64,
    pub version: u64,
    pub visible: bool,
    pub eval_allowed: bool,
}

endpoint!(UpdateArtifactFrame: POST "/v2/living-artifacts/{artifact}/frames/{frame_id}" (artifact, frame_id), Operate => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimArtifactEval {
    pub artifact: LivingArtifactId,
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

endpoint!(ClaimArtifactEval: POST "/v2/living-artifacts/{artifact}/eval/{eval_id}/claim" (artifact, eval_id), Operate => ClaimArtifactEvalReply);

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
    pub artifact: LivingArtifactId,
    pub eval_id: String,
    pub frame_id: String,
    #[serde(flatten)]
    pub reply: ClientEvalReply,
}

endpoint!(ReplyArtifactEval: POST "/v2/living-artifacts/{artifact}/eval/{eval_id}/reply" (artifact, eval_id), Operate => () {
    const MOST: usize = MAX_EVAL_RESULT_BYTES + MAX_EVAL_SCREENSHOT_BASE64_BYTES + 32 * 1024;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerEvalLivingArtifactRequest {
    pub thread: ThreadId,
    pub artifact: LivingArtifactId,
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
pub enum EvalLivingArtifactOutcome {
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
    fn list_living_artifacts_scoped_query_round_trips_through_get_codec() {
        let thread = ThreadId::made_at(42);
        let req = ListLivingArtifacts::for_scope(LivingArtifactScope::Thread(thread));
        let written = endpoint::write(&req).unwrap();
        assert!(written.path.starts_with("/v2/living-artifacts?"));
        assert!(written.body.is_none());
        let query = written.path.split_once('?').unwrap().1;
        let decoded: ListLivingArtifacts = endpoint::read(&[], query, &[]).unwrap();
        assert_eq!(
            decoded.resolved_scope().unwrap(),
            Some(LivingArtifactScope::Thread(thread))
        );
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
            }
        );

        let cleared: ManageArtifactAction =
            serde_json::from_str(r#"{"action":"rename","name":"A","icon":null}"#).unwrap();
        assert_eq!(
            cleared,
            ManageArtifactAction::Rename {
                name: "A".into(),
                icon: Some(None),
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
            }
        );
    }

    #[test]
    fn inspect_and_reply_eval_endpoints_round_trip() {
        let artifact = LivingArtifactId::made_at(9);
        let inspect = InspectLivingArtifact {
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
        let decoded: InspectLivingArtifact =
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
