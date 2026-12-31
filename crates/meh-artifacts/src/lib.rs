mod artifact_check;
mod artifact_create;
mod artifact_edit;
mod artifact_eval;
mod artifact_list;
mod artifact_manage;
mod artifact_open;
mod artifact_read;
mod artifact_state;
mod mcp;

pub use artifact_check::TOOL_NAME as ARTIFACT_CHECK_TOOL;
pub use artifact_create::TOOL_NAME as ARTIFACT_CREATE_TOOL;
pub use artifact_edit::TOOL_NAME as ARTIFACT_EDIT_TOOL;
pub use artifact_eval::TOOL_NAME as ARTIFACT_EVAL_TOOL;
pub use artifact_list::TOOL_NAME as ARTIFACT_LIST_TOOL;
pub use artifact_manage::TOOL_NAME as ARTIFACT_MANAGE_TOOL;
pub use artifact_open::TOOL_NAME as ARTIFACT_OPEN_TOOL;
pub use artifact_read::TOOL_NAME as ARTIFACT_READ_TOOL;
pub use artifact_state::TOOL_NAME as ARTIFACT_STATE_TOOL;
pub use mcp::{McpError, handle_request, tools_list};

use meh_link::{
    api::artifacts::{
        CreateArtifactReply, CreateArtifactRequest, EditArtifactReply, EditArtifactRequest,
        EvalArtifactOutcome, ListArtifactsReply, WorkerEvalArtifactRequest,
        WorkerListArtifactsRequest, WorkerManageArtifactRequest, WorkerMutateArtifactStateRequest,
        WorkerReadArtifactReply, WorkerReadArtifactRequest,
    },
    pairing::Bytes,
};
use meh_proto::{
    artifact::{ArtifactSummary, StateMutationOutcome},
    id::{ArtifactId, ThreadId},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, future::Future, pin::Pin};

pub const SERVER_NAME: &str = meh_link::servers::ARTIFACTS;

const INSTRUCTIONS: &str = "Artifact tools in meh. Artifacts are interactive HTML/JS/CSS apps and \
dashboards hosted on the owning thread's device (`mehd`) with persistent shared JSON state and a \
thin metadata index on the gateway.\n\n\
Runtime bridge (`window.meh`): `meh.state.value` (sync getter) and `await meh.state.get()` (async) \
return the current shared state object, `meh.state.watch(fn)` invokes `fn(state, meta)` immediately \
and on live updates (returning an unsubscribe function), `meh.state.mutate(ops)` and \
`meh.state.change(draft => ...)` apply optimistic shared state patches, `meh.view.get()` and \
`meh.view.set(value)` store ephemeral per-view UI state (camera, zoom, scroll, active tab, up to \
32 KiB) across live version updates without polluting shared state. Never rely on `localStorage`, \
`sessionStorage`, `alert()`, or `confirm()`—they are blocked in the sandboxed frame; use \
`meh.state` for shared data and `meh.view` for local view state. `meh.send(value, { label })` \
prefills a user-initiated message into the composer (`label` is used as a heading above structured \
non-string JSON payloads and ignored when `value` is a string), `meh.copy(text)` copies text, \
`meh.download(data, name)` saves a file (up to 4 MiB), and `meh.theme` (`'dark' | 'light'`), \
`meh.platform`, and `meh.on_context(fn)` expose theme and platform.\n\n\
Read-only live `meh` queries & workspace actions on `window.meh`: `await meh.context()`, \
`await meh.devices()` (online status, OS, CPU/memory/disk load), `await meh.profiles()` (harness \
and live quota readings), `await meh.projects()`, `await meh.spaces()`, \
`await meh.threads(filter?)` (filter by `project`, `space`, `device`, `state`, `include_archived`, \
`limit`), `await meh.prs(filter?)`, `await meh.artifacts(filter?)`, `await meh.automations()`, \
and `meh.subscribe(topic, fn)` (live push on gateway updates; returns unsubscribe fn). User-click \
workspace actions: `meh.openThread(id)`, `meh.openArtifact(id)`, `meh.openFile(path, { line? })`, \
`meh.openLink(url)` (opens an https/http/mailto URL after user confirmation), and \
`meh.toast(message)`. Use these to build live dashboards, fleet monitors, quota trackers, and \
project/space views directly on top of meh. For dashboards that refresh external or computed data \
automatically on a schedule, pair a meh Automation with `artifact_state`.\n\n\
Multi-file bundles support co-located relative imports (`./app.js`, `./styles.css`), `<form>` \
submit handlers, WebAssembly (`wasm-unsafe-eval`), and `data:`/`blob:` media without accessing \
local files. Workflow: build with `artifact_create` (from `html`, inline `files`, or a workspace \
`source_path`), verify layout, mobile width (`platform: 'mobile'`), and console output with \
`artifact_check`, update code with `artifact_edit` (targeted `old`/`new` edits, file updates, or \
`from_folder: true` after editing plain files in the editable folder `path` returned by \
`artifact_create`/`artifact_read`/`artifact_list`, which only the owning thread gets, if it isn't \
sandboxed; other threads send files with `source_path` or `put_files`), \
and patch live state with `artifact_state`. Use `artifact_open` to open or bring an existing \
Artifact into view for the person (in the conversation and workspace). Use `artifact_eval` whenever the user asks what \
they are looking at, pointing at, or seeing in an open Artifact (viewport, camera/scroll position, \
selection, or rendered DOM/UI state)—pass `screenshot: true` to see a live PNG image of the \
visible viewport (great for maps, canvases, and charts) and/or `script` to read live JS/DOM state \
(users can pause inspection at any time). Every Artifact belongs to its root thread (including \
Spaces, which are coordinator threads) and is shared across all subthreads in that family. Use \
`artifact_read`, `artifact_list`, and `artifact_manage` to inspect, search, rename, archive, or \
restore versions.";

pub fn instructions() -> &'static str {
    INSTRUCTIONS
}

pub type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckTheme {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckPlatform {
    Desktop,
    Mobile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckArtifactRequest {
    pub artifact: ArtifactId,
    pub version: Option<u64>,
    pub width: Option<u32>,
    pub theme: CheckTheme,
    pub platform: Option<CheckPlatform>,
    pub script: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckArtifactReply {
    pub report_json: String,
    pub pictures_png_base64: Vec<String>,
}

pub trait ArtifactHost: Send + Sync {
    fn thread(&self) -> ThreadId;

    fn call_id(&self) -> Option<&str> {
        None
    }

    fn tool_meta(&self, eager: bool) -> Option<Map<String, Value>>;

    fn editable_folder_path(&self, _artifact: ArtifactId) -> Option<String> {
        None
    }

    fn read_source_files<'a>(
        &'a self,
        source_path: String,
    ) -> Work<'a, Result<BTreeMap<String, Bytes>, String>>;

    fn create_artifact<'a>(
        &'a self,
        req: CreateArtifactRequest,
    ) -> Work<'a, Result<CreateArtifactReply, String>>;

    fn edit_artifact<'a>(
        &'a self,
        req: EditArtifactRequest,
    ) -> Work<'a, Result<EditArtifactReply, String>>;

    fn read_artifact<'a>(
        &'a self,
        req: WorkerReadArtifactRequest,
    ) -> Work<'a, Result<WorkerReadArtifactReply, String>>;

    fn mutate_state<'a>(
        &'a self,
        req: WorkerMutateArtifactStateRequest,
    ) -> Work<'a, Result<StateMutationOutcome, String>>;

    fn list_artifacts<'a>(
        &'a self,
        req: WorkerListArtifactsRequest,
    ) -> Work<'a, Result<ListArtifactsReply, String>>;

    fn manage_artifact<'a>(
        &'a self,
        req: WorkerManageArtifactRequest,
    ) -> Work<'a, Result<ArtifactSummary, String>>;

    fn check_artifact<'a>(
        &'a self,
        req: CheckArtifactRequest,
    ) -> Work<'a, Result<CheckArtifactReply, String>>;

    fn eval_artifact<'a>(
        &'a self,
        req: WorkerEvalArtifactRequest,
    ) -> Work<'a, Result<EvalArtifactOutcome, String>>;

    fn open_artifact<'a>(
        &'a self,
        artifact: ArtifactId,
    ) -> Work<'a, Result<ArtifactSummary, String>>;
}

pub(crate) fn parse_artifact_id(raw: &str) -> Result<ArtifactId, String> {
    raw.trim()
        .parse::<ArtifactId>()
        .map_err(|e| format!("invalid artifact id '{raw}': {e}"))
}

pub(crate) fn state_op_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "op": {
                "type": "string",
                "enum": ["set", "delete", "merge", "replace_root"],
                "description": "State mutation operation",
            },
            "path": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Object key path (required for set, delete, and merge)",
            },
            "value": {
                "description": "JSON value (for set) or JSON object (for merge and replace_root)",
            },
        },
        "required": ["op"],
    })
}

#[cfg(test)]
mod tests;
