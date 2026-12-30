use super::endpoint::{File, Live, endpoint};
use crate::pairing::Bytes;
use meh_proto::{
    id::{LivingArtifactId, MessageId, ThreadId},
    living_artifact::{
        ArtifactDiagnostic, ArtifactManifest, FileEdit, LivingArtifactKind, LivingArtifactScope,
        LivingArtifactSummary, LivingArtifactVersion, MAX_ARTIFACT_MESSAGE_BYTES, MAX_BUNDLE_BYTES,
        MAX_STATE_BYTES, StateMutation, StateMutationOutcome, StateOp,
    },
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
}

impl ListLivingArtifacts {
    pub fn for_scope(scope: LivingArtifactScope) -> Self {
        Self {
            scope_kind: Some(scope.kind_str().to_owned()),
            scope_id: Some(scope.id_str()),
            ..Self::default()
        }
    }

    pub fn resolved_scope(&self) -> Result<Option<LivingArtifactScope>, String> {
        match (self.scope_kind.as_deref(), self.scope_id.as_deref()) {
            (None, None) => Ok(None),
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blobs: BTreeMap<String, Bytes>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<ArtifactDiagnostic>,
}

endpoint!(ReadLivingArtifact: POST "/v2/living-artifacts/{artifact}/read" (artifact), Read => ReadLivingArtifactReply {
    const MOST: usize = 64 * 1024;
});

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
}

endpoint!(FollowLivingArtifact: GET "/v2/living-artifacts/{artifact}/events" (artifact), Read => Live<LivingArtifactEvent>);

fn deserialize_optional_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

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
    },
    Rename {
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_optional_nullable_string"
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateLivingArtifactReply {
    pub summary: LivingArtifactSummary,
    pub files: ArtifactManifest,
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
}
