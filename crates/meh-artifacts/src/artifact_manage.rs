use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id};
use meh_link::api::living_artifacts::{ManageArtifactAction, WorkerManageLivingArtifactRequest};
use meh_proto::living_artifact::{MAX_ICON_BYTES, MAX_NAME_LEN, normalize_name};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "artifact_manage";

const DESCRIPTION: &str = "Manage an Artifact's lifecycle: rename/change icon, promote to a \
project, space, or global scope, archive or restore from archive, or restore an earlier code \
version or saved state checkpoint.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID",
            },
            "action": {
                "type": "string",
                "enum": [
                    "promote",
                    "archive",
                    "restore_archived",
                    "restore_version",
                    "restore_checkpoint",
                    "rename"
                ],
                "description": "Management action to perform",
            },
            "target_scope": {
                "type": "string",
                "enum": ["project", "space", "global"],
                "description": "Target scope kind (required for action=\"promote\")",
            },
            "target_scope_id": {
                "type": "string",
                "description": "Optional explicit target project or space ID/name for promote (omit for global)",
            },
            "version": {
                "type": "integer",
                "minimum": 1,
                "description": "Version number (required for restore_version and restore_checkpoint)",
            },
            "expected_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Optional current latest_version guard for restore_version / restore_checkpoint",
            },
            "expected_state_rev": {
                "type": "integer",
                "minimum": 0,
                "description": "Optional current state_rev guard for restore_checkpoint",
            },
            "name": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_NAME_LEN,
                "description": "New display name (required for action=\"rename\")",
            },
            "icon": {
                "type": ["string", "null"],
                "maxLength": MAX_ICON_BYTES,
                "description": "Optional new Lucide icon name, or null to clear icon (for action=\"rename\"; omit to leave unchanged)",
            },
        },
        "required": ["id", "action"],
    });
    let mut tool = json!({
        "name": TOOL_NAME,
        "description": DESCRIPTION,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false,
        },
    });
    if let Some(extra) = meta.filter(|extra| !extra.is_empty()) {
        tool["_meta"] = Value::Object(extra);
    }
    tool
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManageInput {
    id: String,
    action: String,
    target_scope: Option<String>,
    target_scope_id: Option<String>,
    version: Option<u64>,
    expected_version: Option<u64>,
    expected_state_rev: Option<u64>,
    name: Option<String>,
    #[serde(default, deserialize_with = "meh_proto::compat_serde::double_option")]
    icon: Option<Option<String>>,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: ManageInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    let action = match input.action.as_str() {
        "promote" => {
            let kind = input
                .target_scope
                .as_deref()
                .ok_or_else(|| "promote requires target_scope".to_owned())?;
            let target = host.resolve_scope(Some(kind), input.target_scope_id.as_deref())?;
            ManageArtifactAction::Promote { target }
        }
        "archive" => ManageArtifactAction::Archive,
        "restore_archived" => ManageArtifactAction::RestoreArchived,
        "restore_version" => {
            let version = input
                .version
                .ok_or_else(|| "restore_version requires version".to_owned())?;
            ManageArtifactAction::RestoreVersion {
                version,
                expected_version: input.expected_version,
            }
        }
        "restore_checkpoint" => {
            let version = input
                .version
                .ok_or_else(|| "restore_checkpoint requires version".to_owned())?;
            ManageArtifactAction::RestoreCheckpoint {
                version,
                expected_version: input.expected_version,
                expected_state_rev: input.expected_state_rev,
            }
        }
        "rename" => {
            let raw = input
                .name
                .as_deref()
                .ok_or_else(|| "rename requires name".to_owned())?;
            let name = normalize_name(raw)?;
            let icon = match input.icon {
                None => None,
                Some(None) => Some(None),
                Some(Some(raw_icon)) => {
                    let trimmed = raw_icon.trim();
                    if trimmed.len() > MAX_ICON_BYTES {
                        return Err(format!("icon must be at most {MAX_ICON_BYTES} bytes"));
                    }
                    if trimmed.is_empty() {
                        Some(None)
                    } else {
                        Some(Some(trimmed.to_owned()))
                    }
                }
            };
            ManageArtifactAction::Rename { name, icon }
        }
        other => return Err(format!("unknown manage action: {other}")),
    };
    let req = WorkerManageLivingArtifactRequest {
        thread: host.thread(),
        artifact,
        action,
    };
    let summary = host.manage_artifact(req).await?;
    let body = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
