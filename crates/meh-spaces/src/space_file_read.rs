use crate::SpaceHost;
use meh_link::api::spaces::{DEFAULT_SPACE_READ_BYTES, MAX_SPACE_READ_BYTES, valid_file_path};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "space_file_read";

const DESCRIPTION: &str = "Read a UTF-8 text or Markdown file from this Space's files/ folder. \
Pass offset and limit to paginate large files.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "path": {
                "type": "string",
                "minLength": 1,
                "description": "Relative path of a UTF-8 text file inside this Space's files/ folder (e.g. \"notes.md\" or \"specs/v2.md\")",
            },
            "offset": {
                "type": "integer",
                "minimum": 0,
                "description": "Byte offset to start reading from (default 0)",
            },
            "limit": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_SPACE_READ_BYTES,
                "description": format!(
                    "Maximum bytes to return (default {DEFAULT_SPACE_READ_BYTES}, max {MAX_SPACE_READ_BYTES})"
                ),
            },
        },
        "required": ["path"],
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileReadInput {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Serialize)]
struct FileReadReply {
    path: String,
    content: String,
    bytes: usize,
    #[serde(skip_serializing_if = "is_zero")]
    offset: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
}

pub async fn execute(host: &dyn SpaceHost, arguments: Value) -> Result<String, String> {
    let input: FileReadInput =
        serde_json::from_value(arguments).map_err(|error| error.to_string())?;
    let path = valid_file_path(&input.path)
        .map_err(str::to_owned)?
        .to_owned();
    if let Some(limit) = input.limit
        && !(1..=MAX_SPACE_READ_BYTES).contains(&limit)
    {
        return Err(format!(
            "limit must be between 1 and {MAX_SPACE_READ_BYTES} bytes"
        ));
    }
    let file = host.read_file(path, input.offset, input.limit).await?;
    let reply = FileReadReply {
        path: file.path,
        content: file.content,
        bytes: file.bytes,
        offset: file.offset,
        truncated: file.truncated,
        next_offset: file.next_offset,
    };
    serde_json::to_string(&reply).map_err(|error| error.to_string())
}
