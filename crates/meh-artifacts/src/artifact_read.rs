use crate::{ArtifactHost, mcp::ToolOutput, parse_artifact_id};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_link::api::artifacts::WorkerReadArtifactRequest;
use meh_proto::artifact::validate_rel_path;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const TOOL_NAME: &str = "artifact_read";

const DESCRIPTION: &str = "Inspect an Artifact's summary, file manifest, current JSON state, and \
runtime diagnostics. Pass `include_files` (e.g. [\"index.html\"]) to also fetch file contents.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": {
                "type": "string",
                "description": "Artifact ID",
            },
            "version": {
                "type": "integer",
                "minimum": 1,
                "description": "Optional historical version number (defaults to latest_version)",
            },
            "include_files": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Relative file paths whose contents should be returned (omit to return only the file manifest)",
            },
            "include_state": {
                "type": "boolean",
                "default": true,
                "description": "Include the artifact's current shared JSON state (default: true)",
            },
            "include_diagnostics": {
                "type": "boolean",
                "default": true,
                "description": "Include recent runtime diagnostics reported by the viewer (default: true)",
            },
        },
        "required": ["id"],
    });
    let mut tool = json!({
        "name": TOOL_NAME,
        "description": DESCRIPTION,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        },
    });
    if let Some(extra) = meta.filter(|extra| !extra.is_empty()) {
        tool["_meta"] = Value::Object(extra);
    }
    tool
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    id: String,
    version: Option<u64>,
    #[serde(default)]
    include_files: Vec<String>,
    #[serde(default = "default_true")]
    include_state: bool,
    #[serde(default = "default_true")]
    include_diagnostics: bool,
}

pub(crate) async fn execute(
    host: &dyn ArtifactHost,
    arguments: Value,
) -> Result<ToolOutput, String> {
    let input: ReadInput =
        serde_json::from_value(arguments).map_err(|e| format!("invalid arguments: {e}"))?;
    let artifact = parse_artifact_id(&input.id)?;
    let mut include_files = Vec::with_capacity(input.include_files.len());
    for path in input.include_files {
        include_files.push(validate_rel_path(&path)?);
    }
    let req = WorkerReadArtifactRequest {
        thread: host.thread(),
        artifact,
        version: input.version,
        include_files,
        include_state: input.include_state,
        include_diagnostics: input.include_diagnostics,
    };
    let reply = host.read_artifact(req).await?;
    let mut file_contents: BTreeMap<String, Value> = BTreeMap::new();
    for (path, bytes) in reply.files {
        let meta = reply.version.files.get(&path);
        let mime = meta
            .map(|m| m.mime.as_str())
            .unwrap_or("application/octet-stream");
        let entry = match String::from_utf8(bytes.0) {
            Ok(text) => json!({
                "mime": mime,
                "bytes": text.len(),
                "text": text,
            }),
            Err(err) => {
                let raw = err.into_bytes();
                json!({
                    "mime": mime,
                    "bytes": raw.len(),
                    "encoding": "base64",
                    "base64": STANDARD.encode(&raw),
                })
            }
        };
        file_contents.insert(path, entry);
    }
    let mut out = Map::new();
    out.insert(
        "summary".to_owned(),
        serde_json::to_value(&reply.summary).map_err(|e| e.to_string())?,
    );
    if let Some(path) = host.editable_folder_path(reply.summary.id) {
        out.insert("path".to_owned(), Value::String(path));
    }
    out.insert(
        "version".to_owned(),
        serde_json::to_value(&reply.version).map_err(|e| e.to_string())?,
    );
    if !file_contents.is_empty() {
        out.insert(
            "file_contents".to_owned(),
            Value::Object(file_contents.into_iter().collect()),
        );
    }
    if let Some(state) = reply.state {
        out.insert("state".to_owned(), state);
    }
    if input.include_diagnostics {
        out.insert(
            "diagnostics".to_owned(),
            serde_json::to_value(&reply.diagnostics).map_err(|e| e.to_string())?,
        );
    }
    let body = serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| e.to_string())?;
    Ok(ToolOutput::text(body))
}
