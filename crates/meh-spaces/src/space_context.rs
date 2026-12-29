use crate::SpaceHost;
use meh_link::api::spaces::{DEFAULT_SPACE_READ_BYTES, MAX_SPACE_READ_BYTES, SpaceLinkedProject};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const TOOL_NAME: &str = "space_context";

const DESCRIPTION: &str = "Read this Space's context: name, brief, MEMORY.md (standing decisions, \
preferences, and active work), linked projects, and top-level files/ entries. Pass memory_offset \
and memory_limit to paginate a large MEMORY.md.";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "memory_offset": {
                "type": "integer",
                "minimum": 0,
                "description": "Byte offset into MEMORY.md to start reading from (default 0)",
            },
            "memory_limit": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_SPACE_READ_BYTES,
                "description": format!(
                    "Maximum bytes of MEMORY.md to return (default {DEFAULT_SPACE_READ_BYTES}, max {MAX_SPACE_READ_BYTES})"
                ),
            },
        },
        "required": [],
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
struct ContextInput {
    memory_offset: Option<usize>,
    memory_limit: Option<usize>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Serialize)]
struct ContextFile {
    name: String,
    is_folder: bool,
    bytes: u64,
}

#[derive(Serialize)]
struct ContextReply {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    brief: String,
    memory: String,
    memory_bytes: usize,
    #[serde(skip_serializing_if = "is_zero")]
    memory_offset: usize,
    memory_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
    memory_live: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_as_of_ms: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    memory_oversized: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    memory_unavailable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_note: Option<String>,
    linked_projects: Vec<SpaceLinkedProject>,
    files: Vec<ContextFile>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    files_unavailable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    files_note: Option<String>,
}

fn memory_note(
    memory_live: bool,
    memory_as_of_ms: Option<u64>,
    memory_oversized: bool,
    memory_unavailable: bool,
) -> Option<String> {
    let base = match (memory_live, memory_as_of_ms.is_some(), memory_unavailable) {
        (true, _, false) => {
            return memory_oversized
                .then(|| "MEMORY.md exceeds the maximum transfer size and was truncated.".into());
        }
        (true, _, true) => {
            "Space folder is unavailable on its owner device; MEMORY.md could not be loaded."
        }
        (false, true, true) => {
            "Space folder is unavailable on its owner device; returning the last cached \
             MEMORY.md snapshot."
        }
        (false, true, false) => {
            "Space owner device is offline; returning the last cached MEMORY.md snapshot."
        }
        (false, false, true) => {
            "Space folder is unavailable on its owner device and no cached MEMORY.md snapshot \
             exists."
        }
        (false, false, false) => {
            "Space owner device is offline and no cached MEMORY.md snapshot exists yet."
        }
    };
    let mut note = base.to_owned();
    if memory_oversized {
        note.push_str(" The cached snapshot was truncated due to size limits.");
    }
    Some(note)
}

pub async fn execute(host: &dyn SpaceHost, arguments: Value) -> Result<String, String> {
    let input: ContextInput =
        serde_json::from_value(arguments).map_err(|error| error.to_string())?;
    if let Some(limit) = input.memory_limit
        && !(1..=MAX_SPACE_READ_BYTES).contains(&limit)
    {
        return Err(format!(
            "memory_limit must be between 1 and {MAX_SPACE_READ_BYTES} bytes"
        ));
    }
    let context = host
        .read_context(input.memory_offset, input.memory_limit)
        .await?;
    let memory_note = memory_note(
        context.memory_live,
        context.memory_as_of_ms,
        context.memory_oversized,
        context.memory_unavailable,
    );
    let files_note = context.files_unavailable.then(|| {
        "Space owner device is offline or the Space folder is unavailable; files/ listing \
         could not be loaded."
            .to_owned()
    });
    let mut linked_projects = context.linked_projects;
    linked_projects.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut files: Vec<_> = context
        .files
        .into_iter()
        .map(|entry| ContextFile {
            name: entry.name,
            is_folder: entry.is_folder,
            bytes: entry.bytes,
        })
        .collect();
    files.sort_by(|a, b| {
        b.is_folder
            .cmp(&a.is_folder)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    let reply = ContextReply {
        name: context.name,
        group: context.group,
        brief: context.brief,
        memory: context.memory,
        memory_bytes: context.memory_bytes,
        memory_offset: context.memory_offset,
        memory_truncated: context.memory_truncated,
        next_offset: context.next_offset,
        memory_live: context.memory_live,
        memory_as_of_ms: context.memory_as_of_ms,
        memory_oversized: context.memory_oversized,
        memory_unavailable: context.memory_unavailable,
        memory_note,
        linked_projects,
        files,
        files_unavailable: context.files_unavailable,
        files_note,
    };
    serde_json::to_string(&reply).map_err(|error| error.to_string())
}
