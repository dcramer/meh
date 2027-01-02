use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id, state_op_schema};
use meh_link::{api::artifacts::EditArtifactRequest, pairing::Bytes};
use meh_proto::artifact::{FileEdit, INDEX_HTML, StateOp, validate_rel_path};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const TOOL_NAME: &str = "artifact_edit";

const DESCRIPTION: &str = "Publish a new version of an existing Artifact using optimistic version \
checking (`expected_version`). Apply targeted `old`/`new` search-replace `edits` on `file` \
(defaults to index.html), add/replace files via `put_files` or `source_path`, commit edits made \
directly in the artifact's local editable folder with `from_folder: true`, remove files via \
`delete_files`, and optionally migrate state with `state_ops` / `next_state_schema_version` or \
record a `save_checkpoint`.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID",
            },
            "expected_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Current latest_version for optimistic concurrency control",
            },
            "expected_state_rev": {
                "type": "integer",
                "minimum": 0,
                "description": "Optional state_rev guard when applying state_ops during an edit",
            },
            "file": {
                "type": "string",
                "description": "Target relative path for `edits` (default: index.html)",
            },
            "edits": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "old": {"type": "string", "minLength": 1},
                        "new": {"type": "string"},
                    },
                    "required": ["old", "new"],
                },
                "description": "Ordered unique search-and-replace edits on `file`",
            },
            "put_files": {
                "type": "object",
                "additionalProperties": {"type": "string"},
                "description": "Map of relative file path to full UTF-8 replacement content",
            },
            "source_path": {
                "type": "string",
                "description": "Optional workspace file or folder to snapshot into put_files. Folder imports exclude hidden files and source maps",
            },
            "from_folder": {
                "type": "boolean",
                "default": false,
                "description": "Commit the current files from this artifact's local editable folder on disk as the new bundle. New hidden files and source maps are left out",
            },
            "delete_files": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Relative file paths to remove from the bundle (cannot delete index.html)",
            },
            "note": {
                "type": "string",
                "description": "Optional short summary of what changed in this version",
            },
            "next_state_schema_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Optional monotonic next state schema version",
            },
            "state_ops": {
                "type": "array",
                "items": state_op_schema(),
                "description": "Optional state migration operations applied atomically with this version",
            },
            "save_checkpoint": {
                "type": "boolean",
                "default": false,
                "description": "Save a restorable state checkpoint alongside this version",
            },
        },
        "required": ["id", "expected_version"],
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
struct EditInput {
    id: String,
    expected_version: u64,
    expected_state_rev: Option<u64>,
    file: Option<String>,
    #[serde(default)]
    edits: Vec<FileEdit>,
    #[serde(default)]
    put_files: BTreeMap<String, String>,
    source_path: Option<String>,
    #[serde(default)]
    from_folder: bool,
    #[serde(default)]
    delete_files: Vec<String>,
    note: Option<String>,
    next_state_schema_version: Option<u32>,
    #[serde(default)]
    state_ops: Vec<StateOp>,
    #[serde(default)]
    save_checkpoint: bool,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: EditInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    let file = match input.file {
        Some(raw) => Some(validate_rel_path(&raw)?),
        None if !input.edits.is_empty() => Some(INDEX_HTML.to_owned()),
        None => None,
    };
    let mut put_files = BTreeMap::new();
    if let Some(source_path) = input.source_path {
        let trimmed = source_path.trim();
        if trimmed.is_empty() {
            return Err("source_path cannot be empty".to_owned());
        }
        put_files.extend(host.read_source_files(trimmed.to_owned()).await?);
    }
    for (path, text) in input.put_files {
        let clean = validate_rel_path(&path)?;
        put_files.insert(clean, Bytes(text.into_bytes()));
    }
    let mut delete_files = Vec::with_capacity(input.delete_files.len());
    for path in input.delete_files {
        let clean = validate_rel_path(&path)?;
        if clean == INDEX_HTML {
            return Err(format!("cannot delete {INDEX_HTML}"));
        }
        delete_files.push(clean);
    }
    if input.edits.is_empty()
        && put_files.is_empty()
        && !input.from_folder
        && delete_files.is_empty()
        && input.state_ops.is_empty()
        && input.next_state_schema_version.is_none()
        && !input.save_checkpoint
    {
        return Err(
            "provide at least one change (edits, put_files, source_path, from_folder, delete_files, state_ops, next_state_schema_version, or save_checkpoint)"
                .to_owned(),
        );
    }
    let req = EditArtifactRequest {
        thread: host.thread(),
        artifact,
        expected_version: input.expected_version,
        expected_state_rev: input.expected_state_rev,
        file,
        edits: input.edits,
        put_files,
        delete_files,
        replace_files: false,
        from_folder: input.from_folder,
        note: input
            .note
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty()),
        next_state_schema_version: input.next_state_schema_version,
        state_ops: input.state_ops,
        save_checkpoint: input.save_checkpoint,
    };
    let reply = host.edit_artifact(req).await?;
    let body = serde_json::to_string_pretty(&json!({
        "id": reply.summary.id,
        "name": reply.summary.name,
        "latest_version": reply.summary.latest_version,
        "state_rev": reply.summary.state_rev,
        "state_schema_version": reply.summary.state_schema_version,
        "files": reply.files,
    }))
    .map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
