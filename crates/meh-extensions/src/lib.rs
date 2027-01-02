pub mod cache;
mod config;
mod join_all;
mod test_runner;
mod thread_snapshot;
mod ts_strip;
mod wasm_runtime;

pub use cache::{CacheAsk, CacheBudget, MemoryCache};
use join_all::join_all;
use meh_link::api::views::PageFiles;
use meh_proto::{
    content::{Block, Data},
    event::{PullRequest, Step, StepStatus},
    extension::{
        self, API, ExtensionMetadata, Ours, Package, PageId, PageOf, PageSource, Program,
        SINCE_PAGES, Service, VIEW, VIEW_CODE, ours_in,
    },
    folder::Look,
    id::{ArtifactId, ProjectId, ThreadId},
    thread::State,
    ui::{Around, Html, MAX_COPY_BYTES, PageGlance, Search, Tone, View},
    widget::Widget,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub use test_runner::{
    Part, Ran, Sample, TestRunner,
    page::{PageState, render_sample},
    report::{Checked, checks},
};
use ts_strip::{MAIN, PAGE};
pub use wasm_runtime::MAX_TEST_DURATION;
use wasm_runtime::{Budget, CallOutcome, CompiledSnapshot, WasmSandbox};

const MOST_ASKED: usize = 1024;
const MOST_REQUESTS: u32 = 20;
const MOST_HTTP_PER_CLICK: u32 = 4;
const MAX_ACTION_TOAST_BYTES: usize = 240;
const READS_WITHIN: Duration = Duration::from_secs(30);
const PAGE_GLANCE_REQUESTS: u32 = 5;
const PAGE_GLANCE_READS_WITHIN: Duration = Duration::from_secs(10);
const NOT_READ: &str = "Available once you keep this extension";
const WIDGET_WORK: u64 = 200_000_000;
const MAX_WIDGET_INPUT_BYTES: usize = 256 * 1024;

fn widget_timeout() -> Duration {
    match std::env::consts::OS {
        "macos" => Duration::from_secs(10),
        _ => Duration::from_secs(2),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WidgetContent {
    Text {
        text: String,
    },
    Image {
        index: usize,
        mime: String,
        bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Audio {
        index: usize,
        mime: String,
        bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        index: usize,
        mime: String,
        bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Structured {
        value: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidgetStep {
    pub tool: String,
    pub status: StepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    #[serde(default)]
    pub content: Vec<WidgetContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
}

fn data_bytes(data: &Data) -> u64 {
    match data {
        Data::Text(text) => text.len() as u64,
        Data::Base64(encoded) => {
            let trimmed = encoded.trim_end_matches('=');
            (trimmed.len() * 3 / 4) as u64
        }
        Data::Blob { bytes, .. } => *bytes,
    }
}

impl WidgetStep {
    pub fn from_step(tool: String, step: &Step) -> Self {
        let mut remaining = MAX_WIDGET_INPUT_BYTES;
        let mut content = Vec::new();
        let mut structured = None;
        for (index, block) in step.result.iter().enumerate() {
            match block {
                Block::Text { text } => {
                    if remaining == 0 {
                        continue;
                    }
                    let take = text.len().min(remaining);
                    let end = text.floor_char_boundary(take);
                    remaining = remaining.saturating_sub(end);
                    content.push(WidgetContent::Text {
                        text: text[..end].to_owned(),
                    });
                }
                Block::Image {
                    mime, data, name, ..
                } => {
                    content.push(WidgetContent::Image {
                        index,
                        mime: mime.clone(),
                        bytes: data_bytes(data),
                        name: name.clone(),
                    });
                }
                Block::Audio { mime, data, .. } => {
                    content.push(WidgetContent::Audio {
                        index,
                        mime: mime.clone(),
                        bytes: data_bytes(data),
                        name: None,
                    });
                }
                Block::Resource {
                    uri, mime, data, ..
                } => {
                    content.push(WidgetContent::File {
                        index,
                        mime: mime.clone(),
                        bytes: data_bytes(data),
                        name: Some(uri.clone()),
                    });
                }
                Block::ResourceLink {
                    uri,
                    name,
                    mime,
                    bytes,
                    ..
                } => {
                    content.push(WidgetContent::File {
                        index,
                        mime: mime
                            .clone()
                            .unwrap_or_else(|| "application/octet-stream".to_owned()),
                        bytes: bytes.unwrap_or(0),
                        name: Some(if name.is_empty() {
                            uri.clone()
                        } else {
                            name.clone()
                        }),
                    });
                }
                Block::Structured { value } => {
                    let size = serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len());
                    if size <= remaining {
                        remaining = remaining.saturating_sub(size);
                        if structured.is_none() {
                            structured = Some(value.clone());
                        }
                        content.push(WidgetContent::Structured {
                            value: value.clone(),
                        });
                    }
                }
                Block::App { .. } => {}
            }
        }
        let input = step.mcp.as_ref().and_then(|mcp| mcp.input.clone());
        Self {
            tool,
            status: step.status,
            input,
            content,
            structured,
        }
    }
}

type Behind = Mutex<Option<Kept>>;

struct Kept {
    of: Option<InAccount>,
    sandbox: WasmSandbox,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    #[serde(rename = "description")]
    _description: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Ask {
    Look(Look),
    List(List),
    Say(Say),
    Account(OfAccount),
    Cache(CacheAsk),
    Artifact(OfArtifact),
    Http(HttpAsk),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum OfArtifact {
    ArtifactFiles,
    ArtifactRead {
        path: String,
    },
    ArtifactState,
    ArtifactBundle {
        #[serde(default = "default_include_state")]
        include_state: bool,
    },
    ArtifactSave {
        #[serde(default)]
        keep: Value,
    },
}

fn default_include_state() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum HttpAsk {
    Http {
        method: String,
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        body: Option<Value>,
        #[serde(default)]
        body_handle: Option<String>,
        #[serde(default)]
        compress: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum OfAccount {
    Get {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_pages: Option<u32>,
        #[serde(skip)]
        most_requests: u32,
        #[serde(skip)]
        within_ms: u64,
    },
    SendThreadsTo {
        to: Option<Destination>,
    },
    Post {
        url: String,
        #[serde(default)]
        body: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    pub url: String,
    pub pointer: String,
    pub label: String,
    #[serde(default)]
    pub value: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum List {
    Threads,
    Subthreads,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadInList {
    pub id: ThreadId,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum Say {
    Send {
        text: String,
    },
    Start {
        title: String,
        text: String,
        #[serde(default)]
        keep: Value,
    },
    Keep {
        #[serde(default)]
        keep: Value,
    },
    Choose {
        #[serde(default)]
        choice: Value,
    },
}

impl Say {
    pub fn reaches_an_agent(&self) -> bool {
        matches!(self, Self::Send { .. } | Self::Start { .. })
    }
}

impl Ask {
    fn reaches_an_agent(&self) -> bool {
        matches!(self, Self::Say(say) if say.reaches_an_agent())
    }

    fn lacks(&self, is: &Ours) -> Option<&'static str> {
        let scopes = &is.scopes;
        let (has_it, named) = match self {
            Self::Look(look @ (Look::Changes | Look::Diff { .. })) => {
                (scopes.looks(look), "scopes.changes")
            }
            Self::Look(look) => (scopes.looks(look), "scopes.read"),
            Self::List(_) => (scopes.threads, "scopes.threads"),
            Self::Say(Say::Send { .. } | Say::Start { .. }) => (scopes.say, "scopes.say"),
            Self::Say(Say::Keep { .. } | Say::Choose { .. }) => return None,
            Self::Account(OfAccount::Get { .. }) => (is.account.is_some(), "account"),
            Self::Account(OfAccount::SendThreadsTo { .. }) => {
                (is.exports_threads(), "settings.exports")
            }
            Self::Account(OfAccount::Post { .. }) => (is.settings_write(), "settings.writes"),
            Self::Artifact(
                OfArtifact::ArtifactFiles
                | OfArtifact::ArtifactRead { .. }
                | OfArtifact::ArtifactState
                | OfArtifact::ArtifactBundle { .. },
            ) => (scopes.artifacts, "scopes.artifacts"),
            Self::Artifact(OfArtifact::ArtifactSave { .. }) | Self::Cache(_) => return None,
            Self::Http(_) => (!is.hosts.is_empty(), "hosts"),
        };
        (!has_it).then_some(named)
    }

    fn is_for(&self, call: &Call) -> bool {
        match self {
            Self::List(List::Threads) => matches!(
                call,
                Call::Page { .. }
                    | Call::PageGlance {
                        of: PageOf::Project,
                        ..
                    }
            ),
            Self::List(List::Subthreads) => {
                matches!(call, Call::Panel { .. } | Call::Click { .. })
            }
            Self::Look(_) => matches!(call, Call::Glance | Call::Panel { .. } | Call::Click { .. }),
            Self::Say(_) => matches!(call, Call::Click { .. }),
            Self::Account(OfAccount::Get { .. }) => matches!(
                call,
                Call::Settings { .. }
                    | Call::PageOfAccount { .. }
                    | Call::PageGlance {
                        of: PageOf::Account,
                        ..
                    }
            ),
            Self::Account(OfAccount::SendThreadsTo { .. } | OfAccount::Post { .. }) => {
                matches!(call, Call::ClickInSettings { .. })
            }
            Self::Artifact(
                OfArtifact::ArtifactFiles
                | OfArtifact::ArtifactRead { .. }
                | OfArtifact::ArtifactState
                | OfArtifact::ArtifactBundle { .. },
            ) => matches!(
                call,
                Call::ArtifactGlance
                    | Call::Artifact { .. }
                    | Call::ClickInArtifact { .. }
                    | Call::DescribeTool { .. }
                    | Call::RunTool { .. }
            ),
            Self::Artifact(OfArtifact::ArtifactSave { .. }) => {
                matches!(call, Call::ClickInArtifact { .. } | Call::RunTool { .. })
            }
            Self::Http(_) => matches!(call, Call::ClickInArtifact { .. } | Call::RunTool { .. }),
            Self::Cache(_) => !matches!(call, Call::DescribeTool { .. }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub project: String,
    pub is_chat: bool,
    pub pull_request: Option<PullRequest>,
    pub github: Option<GitHub>,
    #[serde(default)]
    pub options: BTreeMap<String, bool>,
    #[serde(skip)]
    pub notes: ExtensionMetadata,
    #[serde(skip)]
    pub choices: ExtensionMetadata,
    #[serde(skip)]
    pub resources: BTreeMap<String, ResourceRead>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceRead {
    Data(Value),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    #[serde(default)]
    pub options: BTreeMap<String, bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ArtifactAccount {
    pub signed_in: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Artifact {
    pub id: ArtifactId,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub version: u64,
    pub state_rev: u64,
    pub updated_at_ms: u64,
    pub scope: String,
    pub archived: bool,
    pub is_sandboxed: bool,
    pub hosts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<ArtifactAccount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPromptFact {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub words: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<String>,
    #[serde(default)]
    pub is_mono: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPromptHint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge_icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declined: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<ToolPromptFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_state: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolRunResult {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionFeedback {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toast: Option<String>,
}

impl ActionFeedback {
    fn normalized(self) -> Result<Self, String> {
        let copy = self
            .copy
            .filter(|text| !text.is_empty())
            .map(|text| {
                if text.len() > MAX_COPY_BYTES {
                    Err("action copy text exceeds 16 KiB".to_owned())
                } else {
                    Ok(text)
                }
            })
            .transpose()?;
        let toast = self
            .toast
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .map(|text| {
                if text.len() > MAX_ACTION_TOAST_BYTES {
                    Err("action toast exceeds 240 bytes".to_owned())
                } else {
                    Ok(text)
                }
            })
            .transpose()?;
        Ok(Self { copy, toast })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct InAccount {
    #[serde(skip)]
    pub sign_in: String,
    pub account: Account,
    pub sends_to: Option<SendsTo>,
    #[serde(default)]
    pub options: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Account {
    pub signed_in: bool,
    pub site: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SendsTo {
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GitHub {
    pub repository: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "call", rename_all = "snake_case")]
enum Call {
    Glance,
    PageGlance {
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<PageId>,
        #[serde(skip)]
        of: PageOf,
    },
    Panel {
        at: Value,
    },
    Page {
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<PageId>,
        at: Value,
        reload: bool,
    },
    PageOfAccount {
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<PageId>,
        at: Value,
        reload: bool,
    },
    Click {
        does: String,
        about: Value,
    },
    Settings {
        #[serde(skip_serializing_if = "Option::is_none")]
        at: Option<Value>,
    },
    ClickInSettings {
        does: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        about: Option<Value>,
    },
    ArtifactGlance,
    Artifact {
        at: Value,
    },
    ClickInArtifact {
        does: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        about: Option<Value>,
    },
    DescribeTool {
        tool: String,
        args: Value,
        hosts: Vec<String>,
    },
    RunTool {
        tool: String,
        args: Value,
        hosts: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        idempotency_key: Option<String>,
    },
}

#[derive(Deserialize)]
pub struct Action {
    pub does: String,
    #[serde(default)]
    pub about: Option<Value>,
}

impl Action {
    pub fn of(its: Value) -> Result<Self, String> {
        serde_json::from_value(its).map_err(|_| "that button does nothing".to_owned())
    }
}

#[derive(Deserialize)]
struct Got {
    #[serde(default)]
    requests: u32,
    #[serde(default)]
    failed: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glance {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub more: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Drawn {
    #[serde(flatten)]
    pub view: View,
    #[serde(flatten)]
    pub around: Around,
}

#[derive(Serialize)]
struct Asked<'a> {
    #[serde(flatten)]
    call: &'a Call,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    of: Option<Of<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Of<'a> {
    Thread(Its<'a>),
    Project(&'a Project),
    Account(&'a InAccount),
    Artifact(&'a Artifact),
}

#[derive(Serialize)]
struct Its<'a> {
    #[serde(flatten)]
    thread: &'a Thread,
    kept: Option<&'a Value>,
    chosen: Option<&'a Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    resources: BTreeMap<&'a str, ResourceRead>,
}

struct SoFar {
    asked: usize,
    requests: u32,
    most_requests: u32,
    reads_within: Duration,
    has_read_for: Duration,
    has_told_an_agent: bool,
    has_posted: bool,
    http_calls: u32,
}

impl Default for SoFar {
    fn default() -> Self {
        Self {
            asked: 0,
            requests: 0,
            most_requests: MOST_REQUESTS,
            reads_within: READS_WITHIN,
            has_read_for: Duration::ZERO,
            has_told_an_agent: false,
            has_posted: false,
            http_calls: 0,
        }
    }
}

impl SoFar {
    fn for_call(call: &Call) -> Self {
        match call {
            Call::PageGlance { .. } => Self {
                most_requests: PAGE_GLANCE_REQUESTS,
                reads_within: PAGE_GLANCE_READS_WITHIN,
                ..Self::default()
            },
            _ => Self::default(),
        }
    }

    fn may_still_read(&mut self, at: u32, at_once: u32) -> Result<(u32, u64), String> {
        let requests = self.most_requests.saturating_sub(self.requests);
        if at >= requests {
            return Err(format!(
                "it can ask {} times for each drawing",
                self.most_requests
            ));
        }
        let most_requests = (requests / at_once).max(1);
        let left = self
            .reads_within
            .saturating_sub(self.has_read_for)
            .as_millis();
        if left == 0 {
            let most = self.reads_within.as_secs();
            return Err(format!("it can read for {most} seconds for each drawing"));
        }
        Ok((most_requests, u64::try_from(left).unwrap_or(u64::MAX)))
    }

    fn has_read(&mut self, got: Result<Value, String>) -> Result<Value, String> {
        let read = got.and_then(|got| {
            let its = Got::deserialize(&got).map_err(|error| error.to_string())?;
            Ok((got, its))
        });
        let requests = read.as_ref().map_or(0, |(_, its)| its.requests);
        self.requests += requests.max(1);
        let (got, its) = read?;
        its.failed.map_or(Ok(got), Err)
    }
}

pub struct Extension {
    pub id: String,
    pub is: Ours,
    pub program: Option<Program>,
    pub service: Option<Service>,
    pub is_tried: bool,
    code: String,
    html: Option<PageSource>,
    ready: Option<CompiledSnapshot>,
    widget_ready: Mutex<Option<CompiledSnapshot>>,
    sandbox: Behind,
    settings_sandbox: Behind,
    page_of_account_sandbox: Behind,
    artifact_sandbox: Behind,
    tool_sandbox: Behind,
}

impl Extension {
    pub fn read(package: &Package) -> Result<Self, String> {
        let it: Manifest = serde_json::from_str(&package.manifest)
            .map_err(|error| format!("plugin.json can't be read: {error}"))?;
        let is = ours_in(&package.manifest)?;
        if is.api > API {
            return Err("it requires a newer version of meh".to_owned());
        }
        Ok(Self {
            id: it.name,
            is,
            program: package.program()?,
            service: package.service()?,
            is_tried: false,
            code: ts_strip::strip_types(&package.code, MAIN)?,
            html: package.view.clone(),
            ready: None,
            widget_ready: Mutex::default(),
            sandbox: Behind::default(),
            settings_sandbox: Behind::default(),
            page_of_account_sandbox: Behind::default(),
            artifact_sandbox: Behind::default(),
            tool_sandbox: Behind::default(),
        })
    }

    pub fn kept(id: &str, package: &Package) -> Result<Self, String> {
        let id = id.to_owned();
        Ok(Self {
            id,
            ..Self::own(package)?
        })
    }

    pub fn own(package: &Package) -> Result<Self, String> {
        let it = Self::read(package)?;
        package.name()?;
        let (panel, page) = (it.is.panel.as_ref(), it.is.page.as_ref());
        let all = [
            ("panel", panel.map(|its| &its.named.name)),
            (
                "artifact",
                it.is.artifact.as_ref().map(|its| &its.named.name),
            ),
            ("page", page.map(|its| &its.named.name)),
            (
                "screens",
                it.is.server.screens.as_ref().map(|its| &its.name),
            ),
        ];
        let is_unnamed = |name: &String| name.trim().is_empty();
        if let Some((what, _)) = all.iter().find(|(_, name)| name.is_some_and(is_unnamed)) {
            return Err(format!("plugin.json: {what} needs a name"));
        }
        for (id, named_page) in &it.is.pages {
            if is_unnamed(&named_page.named.name) {
                return Err(format!("plugin.json: pages.{id} needs a name"));
            }
        }
        if package.brings().is_nothing() && it.is.account.is_none() {
            return Err(
                "plugin.json: it needs a panel, a page, settings, screens or a server".to_owned(),
            );
        }
        if it.is.shown_as().name.trim().is_empty() {
            return Err("plugin.json: it needs a name in tools.meh".to_owned());
        }
        if it.is.server.screens.is_some() && it.program.is_none() {
            return Err("plugin.json: screens needs a server in mcp.json".to_owned());
        }
        if !it.is.resources.is_empty() && it.service.is_none() {
            return Err("plugin.json: resources needs a server with a url in mcp.json".to_owned());
        }
        if !it.is.thread_events.is_empty() && it.service.is_none() {
            return Err(
                "plugin.json: thread_events requires a server with a URL in mcp.json".to_owned(),
            );
        }
        if !it.is.widgets.is_empty() && it.program.is_none() && it.service.is_none() {
            return Err("plugin.json: widgets needs a server in mcp.json".to_owned());
        }
        Ok(Self {
            id: extension::own_id(&it.id),
            ..it
        })
    }

    pub fn tried(package: &Package) -> Result<Self, String> {
        package.can_be_yours()?;
        let it = Self::own(package)?;
        it.page_files()?;
        Ok(Self {
            is_tried: true,
            ..it
        })
    }

    pub fn page_files(&self) -> Result<Option<PageFiles>, String> {
        let Some(PageSource { html, code }) = &self.html else {
            return Ok(None);
        };
        Ok(Some(PageFiles {
            html: html.clone(),
            code: ts_strip::strip_types(code, PAGE)?.into(),
        }))
    }

    pub fn has_each_part(&self) -> Result<(), String> {
        let pages: Vec<_> = self.is.pages.keys().map(PageId::as_str).collect();
        let widgets: Vec<_> = self.is.widgets.iter().map(String::as_str).collect();
        let tools: Vec<_> = self.is.tools.iter().map(|t| t.name.as_str()).collect();
        self.has_parts(&self.is.drawn_parts(), &pages, &widgets, &tools)
    }

    fn has_parts(
        &self,
        parts: &[&str],
        pages: &[&str],
        widgets: &[&str],
        tools: &[&str],
    ) -> Result<(), String> {
        if parts.is_empty() && pages.is_empty() && widgets.is_empty() && tools.is_empty() {
            return Ok(());
        }
        match self.sandbox()?.call(&json!({
            "call": "check",
            "parts": parts,
            "pages": pages,
            "widgets": widgets,
            "tools": tools,
        }))? {
            CallOutcome::Failed(why) => Err(why),
            CallOutcome::Said(_) | CallOutcome::Asks(_) => Ok(()),
        }
    }

    pub fn has_widget(&self, tool: &str) -> bool {
        self.is.widgets.iter().any(|name| name == tool)
    }

    pub fn render_widget(&self, step: &WidgetStep) -> Result<Option<Widget>, String> {
        if !self.has_widget(&step.tool) {
            return Ok(None);
        }
        let mut sandbox = self.widget_sandbox()?;
        let called = sandbox.call(&json!({
            "call": "widget",
            "tool": &step.tool,
            "step": step,
        }))?;
        match called {
            CallOutcome::Asks(_) => Err("a widget can't ask meh for anything".to_owned()),
            CallOutcome::Failed(why) => Err(why),
            CallOutcome::Said(words) => {
                let value: Value = shown(&words)?;
                if value.is_null() {
                    return Ok(None);
                }
                if value.get("up").is_some()
                    || value.get("search").is_some()
                    || value.get("trail").is_some()
                    || value.get("updated_ms").is_some()
                {
                    return Err(
                        "a widget can't use ui.under, ui.search, ui.updated or a trail".to_owned(),
                    );
                }
                if has_nested_updated_ms(&value) {
                    return Err(
                        "ui.updated only works on the top-level view, not inside a column"
                            .to_owned(),
                    );
                }
                let drawn: Drawn = serde_json::from_value(value)
                    .map_err(|_| "it returned an invalid widget".to_owned())?;
                if drawn.around != Around::default() {
                    return Err(
                        "a widget can't use ui.under, ui.search, ui.updated or a trail".to_owned(),
                    );
                }
                Widget::from_view(drawn.view).map(Some)
            }
        }
    }

    fn widget_sandbox(&self) -> Result<WasmSandbox, String> {
        let budget = Arc::new(Budget::new(WIDGET_WORK, widget_timeout()));
        let mut slot = self.widget_ready.lock().unwrap();
        if let Some(ready) = slot.as_ref() {
            return ready.starts_with(Some(budget));
        }
        let load_budget = Arc::new(Budget::new(WIDGET_WORK, widget_timeout()));
        let loaded = WasmSandbox::around(&self.code, Some(load_budget))?;
        if loaded.has_asked() {
            return Err("a widget can't ask meh for anything".to_owned());
        }
        let ready = loaded.ready_without_budget();
        let sandbox = ready.starts_with(Some(budget))?;
        *slot = Some(ready);
        Ok(sandbox)
    }

    fn sandbox(&self) -> Result<WasmSandbox, String> {
        match &self.ready {
            Some(ready) => ready.starts(),
            None => self.loads(None),
        }
    }

    fn loads(&self, budget: Option<Arc<Budget>>) -> Result<WasmSandbox, String> {
        WasmSandbox::around(&self.code, budget)
    }

    fn forgets(&self) {
        for behind in [
            &self.sandbox,
            &self.settings_sandbox,
            &self.page_of_account_sandbox,
            &self.artifact_sandbox,
            &self.tool_sandbox,
        ] {
            behind.lock().unwrap().take();
        }
    }

    pub async fn glance<F>(
        &self,
        thread: &Thread,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<Glance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            return Ok(None);
        }
        let of = Of::Thread(self.its(thread));
        shown(&self.run(of, &Call::Glance, host).await?)
    }

    pub async fn panel<F>(
        &self,
        thread: &Thread,
        at: Value,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            let (title, text) = match self.is.has_any_account_page() {
                true => (
                    "This extension has a page",
                    "It's available once you keep the extension and sign in.",
                ),
                false => ("Nothing open yet", "Anything it opens gets its own panel."),
            };
            return Ok(Drawn {
                view: View::nothing_since(title, text),
                around: Around::default(),
            });
        }
        let of = Of::Thread(self.its_with_resources(thread));
        let drew = self.draw(of, &Call::Panel { at }, host).await;
        Ok(drew?.drawn)
    }

    pub async fn click<F>(
        &self,
        thread: &Thread,
        (does, about): (String, Value),
        host: impl Fn(Ask) -> F,
    ) -> Result<(), String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            return Err("it has no panel".to_owned());
        }
        let of = Of::Thread(self.its(thread));
        let ran = self.run(of, &Call::Click { does, about }, host).await;
        ran.map(drop)
    }

    pub fn has_page_glance(&self, page: Option<PageId>) -> Result<bool, String> {
        self.has_page_glance_for(page, None)
    }

    pub fn has_page_glance_for(
        &self,
        page: Option<PageId>,
        account: Option<&InAccount>,
    ) -> Result<bool, String> {
        if self.is.api < SINCE_PAGES || self.is.page_by_id(page).is_none() {
            return Ok(false);
        }
        let behind = match account {
            Some(_) => &self.page_of_account_sandbox,
            None => &self.sandbox,
        };
        let expected = account.cloned();
        let ready = behind.lock().unwrap().take();
        let mut sandbox = match ready.filter(|kept| kept.of == expected) {
            Some(kept) => kept.sandbox,
            None => self.sandbox()?,
        };
        let result = sandbox.call(&json!({"call": "has_page_glance", "page": page}))?;
        *behind.lock().unwrap() = Some(Kept {
            of: expected,
            sandbox,
        });
        match result {
            CallOutcome::Said(words) => shown(&words),
            CallOutcome::Failed(why) => Err(why),
            CallOutcome::Asks(_) => Ok(false),
        }
    }

    pub async fn page_glance<F>(
        &self,
        project: &Project,
        page: Option<PageId>,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<PageGlance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.run_page_glance(Of::Project(project), page, host).await
    }

    pub async fn page_glance_of_account<F>(
        &self,
        its: &InAccount,
        page: Option<PageId>,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<PageGlance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.run_page_glance(Of::Account(its), page, host).await
    }

    async fn run_page_glance<F>(
        &self,
        of: Of<'_>,
        page: Option<PageId>,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<PageGlance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.is.check_ui_kit_api("page.glance")?;
        let page_of = match of {
            Of::Project(_) => PageOf::Project,
            Of::Account(_) => PageOf::Account,
            Of::Thread(_) | Of::Artifact(_) => {
                return Err("a panel doesn't use page.glance".to_owned());
            }
        };
        let call = Call::PageGlance { page, of: page_of };
        self.has_it(&call)?;
        let said = self.run(of, &call, host).await?;
        let raw: Option<PageGlance> = shown(&said)?;
        match raw {
            None => Ok(None),
            Some(glance) => glance.normalized().map_err(str::to_owned),
        }
    }

    pub async fn page<F>(
        &self,
        project: &Project,
        page: Option<PageId>,
        at: Value,
        reload: bool,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Project(project);
        let drew = self.draw(of, &Call::Page { page, at, reload }, host).await;
        Ok(drew?.drawn)
    }

    pub async fn page_of_account<F>(
        &self,
        its: &InAccount,
        page: Option<PageId>,
        at: Value,
        reload: bool,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Account(its);
        let drew = self
            .draw(of, &Call::PageOfAccount { page, at, reload }, host)
            .await;
        Ok(drew?.drawn)
    }

    pub async fn settings<F>(
        &self,
        its: &InAccount,
        at: Option<Value>,
        host: impl Fn(Ask) -> F,
    ) -> Result<View, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Account(its);
        let drew = self.draw(of, &Call::Settings { at }, host).await;
        Ok(drew?.drawn.view)
    }

    pub async fn click_in_settings<F>(
        &self,
        its: &InAccount,
        does: String,
        about: Option<Value>,
        host: impl Fn(Ask) -> F,
    ) -> Result<(), String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.has_settings()?;
        let call = Call::ClickInSettings { does, about };
        self.run(Of::Account(its), &call, host).await.map(drop)
    }

    pub async fn artifact_glance<F>(
        &self,
        artifact: &Artifact,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<Glance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.artifact.is_none() {
            return Ok(None);
        }
        shown(
            &self
                .run(Of::Artifact(artifact), &Call::ArtifactGlance, host)
                .await?,
        )
    }

    pub async fn artifact<F>(
        &self,
        artifact: &Artifact,
        at: Value,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.artifact.is_none() {
            return Err("it has no artifact view".to_owned());
        }
        let drew = self
            .draw(Of::Artifact(artifact), &Call::Artifact { at }, host)
            .await;
        Ok(drew?.drawn)
    }

    pub async fn click_in_artifact<F>(
        &self,
        artifact: &Artifact,
        does: String,
        about: Option<Value>,
        host: impl Fn(Ask) -> F,
    ) -> Result<ActionFeedback, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.artifact.is_none() {
            return Err("it has no artifact view".to_owned());
        }
        let call = Call::ClickInArtifact { does, about };
        let said = self.run(Of::Artifact(artifact), &call, host).await?;
        let raw: Option<ActionFeedback> = shown(&said)?;
        raw.unwrap_or_default().normalized()
    }

    pub async fn describe_tool<F>(
        &self,
        tool: &str,
        args: Value,
        artifact: Option<&Artifact>,
        hosts: Vec<String>,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<ToolPromptHint>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if !self.is.tools.iter().any(|item| item.name == tool) {
            return Err(format!("it has no tool called {tool}"));
        }
        let call = Call::DescribeTool {
            tool: tool.to_owned(),
            args,
            hosts,
        };
        let said = self
            .run_opt(artifact.map(Of::Artifact), &call, host)
            .await?;
        shown(&said)
    }

    pub async fn run_tool<F>(
        &self,
        tool: &str,
        args: Value,
        artifact: Option<&Artifact>,
        hosts: Vec<String>,
        idempotency_key: Option<String>,
        host: impl Fn(Ask) -> F,
    ) -> Result<ToolRunResult, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if !self.is.tools.iter().any(|item| item.name == tool) {
            return Err(format!("it has no tool called {tool}"));
        }
        let call = Call::RunTool {
            tool: tool.to_owned(),
            args,
            hosts,
            idempotency_key,
        };
        let said = self
            .run_opt(artifact.map(Of::Artifact), &call, host)
            .await?;
        shown(&said)
    }

    fn has_settings(&self) -> Result<(), String> {
        match self.is.settings.is_some() && !self.is_tried {
            true => Ok(()),
            false => Err("it has no settings".to_owned()),
        }
    }

    fn sandbox_for(&self, call: &Call) -> &Behind {
        match call {
            Call::Settings { .. } | Call::ClickInSettings { .. } => &self.settings_sandbox,
            Call::PageOfAccount { .. }
            | Call::PageGlance {
                of: PageOf::Account,
                ..
            } => &self.page_of_account_sandbox,
            Call::ArtifactGlance | Call::Artifact { .. } | Call::ClickInArtifact { .. } => {
                &self.artifact_sandbox
            }
            Call::DescribeTool { .. } | Call::RunTool { .. } => &self.tool_sandbox,
            Call::Glance
            | Call::PageGlance {
                of: PageOf::Project,
                ..
            }
            | Call::Panel { .. }
            | Call::Page { .. }
            | Call::Click { .. } => &self.sandbox,
        }
    }

    fn has_it(&self, call: &Call) -> Result<(), String> {
        let why = match call {
            Call::Page { page, .. }
            | Call::PageGlance {
                page,
                of: PageOf::Project,
            } if self.is.page_by_id(*page).map(|its| its.of) != Some(PageOf::Project) => {
                "it has no page of a project"
            }
            Call::PageOfAccount { page, .. }
            | Call::PageGlance {
                page,
                of: PageOf::Account,
            } if self.is_tried
                || self.is.page_by_id(*page).map(|its| its.of) != Some(PageOf::Account) =>
            {
                "it has no page of an account"
            }
            Call::Settings { .. } => return self.has_settings(),
            Call::Panel { .. } if self.is.panel.is_none() => "it has no panel",
            Call::Artifact { .. } | Call::ArtifactGlance | Call::ClickInArtifact { .. }
                if self.is.artifact.is_none() =>
            {
                "it has no artifact view"
            }
            _ => return Ok(()),
        };
        Err(why.to_owned())
    }

    async fn draw<F>(
        &self,
        of: Of<'_>,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drew, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.has_it(call)?;
        let said = self.run(of, call, host).await?;
        let raw: Value = shown(&said)?;
        if has_nested_updated_ms(&raw) {
            return Err(
                "ui.updated only works on the top-level view, not inside a column".to_owned(),
            );
        }
        let drawn: Drawn = serde_json::from_value(raw)
            .map_err(|error| format!("meh can't show what it returned: {error}"))?;
        self.may_be_drawn(call, &drawn)?;
        Ok(Drew { said, drawn })
    }

    fn may_be_drawn(&self, call: &Call, drawn: &Drawn) -> Result<(), String> {
        let is_panel = matches!(call, Call::Panel { .. });
        let is_artifact = matches!(call, Call::Artifact { .. });
        let is_page = matches!(call, Call::Page { .. } | Call::PageOfAccount { .. });
        let files = drawn.view.files();
        if drawn.view.is_only_for_meh() {
            return Err("an extension can't open a page or a terminal".to_owned());
        }
        if let Some(why) = drawn.view.mistake() {
            return Err(why.to_owned());
        }
        if !files.is_empty() && !is_panel {
            return Err("only a panel can have ui.file, or code that saves".to_owned());
        }
        self.is.may_show(&files)?;
        if drawn.around.search.is_some() && !is_panel {
            return Err(
                "only a panel can have ui.search. To find rows that are there, give ui.rows a find"
                    .to_owned(),
            );
        }
        if drawn.around.updated_ms.is_some() {
            if matches!(call, Call::Settings { .. }) {
                return Err("ui.updated works in a panel or a page, not in settings".to_owned());
            }
            self.is.check_page_primitives_api("ui.updated")?;
        }
        if drawn.view.has_timing() {
            self.is
                .check_page_primitives_api("row timing and total_ms")?;
        }
        if !drawn.around.trail.is_empty() && !is_panel && !is_page && !is_artifact {
            return Err("only a panel, artifact or page can have a trail".to_owned());
        }
        if !drawn.around.trail.is_empty() && is_page {
            self.is.check_ui_kit_api("a trail on a page")?;
        }
        if drawn.view.uses_api_19() {
            self.is
                .check_ui_kit_api("ui.stats, ui.chart, ui.prompt and row tone")?;
        }
        if matches!(call, Call::Settings { .. }) && drawn.view.has_prompts() {
            return Err("settings can't have prompt buttons".to_owned());
        }
        if is_artifact && drawn.view.has_prompts() {
            return Err("an artifact view can't have prompt buttons".to_owned());
        }
        if drawn.view.has_sign_ins() && !(is_artifact && self.is.resource_host().is_some()) {
            return Err(
                "ui.sign_in is for an artifact view, with an account for a resource".to_owned(),
            );
        }
        let destinations = drawn.view.destinations();
        if !destinations.is_empty() {
            self.is.check_page_primitives_api("destination")?;
            let caller_scope = match call {
                Call::Page { .. } => PageOf::Project,
                Call::PageOfAccount { .. } => PageOf::Account,
                Call::Panel { .. } => {
                    return Err("only a page can use destination, not a panel".to_owned());
                }
                Call::Settings { .. } => {
                    return Err("only a page can use destination, not settings".to_owned());
                }
                _ => {
                    return Err("only a page can use destination".to_owned());
                }
            };
            for dest in destinations {
                let Some(target) = self.is.page_by_id(dest.page) else {
                    return Err(match dest.page {
                        None => "destination targets the primary page, which isn't declared in plugin.json"
                            .to_owned(),
                        Some(id) => format!(
                            "destination targets pages.{id}, which isn't declared in plugin.json"
                        ),
                    });
                };
                if target.of != caller_scope {
                    return Err(
                        "destination can only target another page of the same scope".to_owned()
                    );
                }
            }
        }
        let search = drawn.around.search.as_ref();
        if let Some(why) = search.and_then(Search::mistake) {
            return Err(why.to_owned());
        }
        if is_page && drawn.view.has_actions() {
            return Err("a page can't have buttons with an action, only a panel can".to_owned());
        }
        if let Some(its) = drawn.view.html() {
            if is_artifact {
                return Err("ui.html is not available in artifact views".to_owned());
            }
            self.check_html(call, its, &drawn.around)?;
        }
        if (matches!(call, Call::PageOfAccount { .. }) || is_artifact) && drawn.view.has_a_graph() {
            return Err("this view can't have a graph".to_owned());
        }
        Ok(())
    }

    fn check_html(&self, call: &Call, its: &Html, around: &Around) -> Result<(), String> {
        self.is.check_html_scope("ui.html")?;
        if self.html.is_none() {
            return Err(format!("ui.html needs {VIEW} and {VIEW_CODE}"));
        }
        if around.search.is_some() {
            return Err("a page with ui.html draws its own search".to_owned());
        }
        let has_threads = its.threads.is_some();
        match call {
            Call::Settings { .. } => {
                return Err("ui.html is for a panel or a page, not for settings".to_owned());
            }
            Call::PageOfAccount { .. } if has_threads => {
                return Err("a page of an account can't have threads".to_owned());
            }
            Call::PageOfAccount { .. } => return Ok(()),
            _ => {}
        }
        if has_threads && !self.is.scopes.thread_activity {
            return Err("threads in ui.html need \"thread_activity\": true in scopes".to_owned());
        }
        match its.text.trim().is_empty() {
            true => {
                Err("ui.html needs text here: it's all that an agent reads of the page".to_owned())
            }
            false => Ok(()),
        }
    }

    fn its<'a>(&self, thread: &'a Thread) -> Its<'a> {
        Its {
            thread,
            kept: thread.notes.get(&self.id),
            chosen: thread.choices.get(&self.id),
            resources: BTreeMap::new(),
        }
    }

    fn its_with_resources<'a>(&'a self, thread: &'a Thread) -> Its<'a> {
        let all = self.is.resources.ids().map(|id| {
            let read = thread.resources.get(id).cloned();
            let unread = || ResourceRead::Failed(NOT_READ.to_owned());
            (id, read.unwrap_or_else(unread))
        });
        Its {
            resources: all.collect(),
            ..self.its(thread)
        }
    }

    async fn run<F>(
        &self,
        of: Of<'_>,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<String, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.run_opt(Some(of), call, host).await
    }

    async fn run_opt<F>(
        &self,
        of: Option<Of<'_>>,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<String, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let behind = self.sandbox_for(call);
        let account = match &of {
            Some(Of::Account(its)) => Some((*its).clone()),
            Some(Of::Thread(_) | Of::Project(_) | Of::Artifact(_)) | None => None,
        };
        let ready = behind.lock().unwrap().take();
        let mut sandbox = match ready.filter(|kept| kept.of == account) {
            Some(kept) => kept.sandbox,
            None => self.sandbox()?,
        };
        let keep = |sandbox| {
            *behind.lock().unwrap() = Some(Kept {
                of: account,
                sandbox,
            })
        };
        let asked = Asked { call, of };
        let mut outcome = sandbox.call(&asked)?;
        let mut so_far = SoFar::for_call(call);
        loop {
            let asks = match outcome {
                CallOutcome::Said(words) => {
                    keep(sandbox);
                    return Ok(words);
                }
                CallOutcome::Failed(why) => {
                    keep(sandbox);
                    return Err(why);
                }
                CallOutcome::Asks(asks) if asks.is_empty() => {
                    return Err("The extension didn't return a result.".to_owned());
                }
                CallOutcome::Asks(asks) => asks,
            };
            so_far.asked += asks.len();
            if so_far.asked > MOST_ASKED {
                return Err("Stopped: too many requests.".to_owned());
            }
            let answers = self.answers(call, &asks, &mut so_far, &host).await;
            outcome = sandbox.answers(asks.iter().map(|ask| ask.id).zip(answers))?;
        }
    }

    async fn answers<F>(
        &self,
        call: &Call,
        asks: &[wasm_runtime::HostCall],
        so_far: &mut SoFar,
        host: &impl Fn(Ask) -> F,
    ) -> Vec<Result<Value, String>>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let mut items: Vec<(bool, Result<Ask, String>)> = asks
            .iter()
            .map(|ask| {
                let parsed = self.may_ask(call, &ask.words, so_far);
                let is_read = matches!(&parsed, Ok(Ask::Account(OfAccount::Get { .. })));
                (is_read, parsed)
            })
            .collect();
        let reads = items.iter().filter(|(is_read, _)| *is_read).count() as u32;
        if reads == 0 {
            let mut answers = Vec::with_capacity(items.len());
            for (_, ask) in items {
                answers.push(match ask {
                    Ok(ask) => host(ask).await,
                    Err(why) => Err(why),
                });
            }
            return answers;
        }
        let mut at = 0;
        for (is_read, ask) in &mut items {
            if !*is_read {
                continue;
            }
            if let Ok(Ask::Account(OfAccount::Get {
                most_requests,
                within_ms,
                ..
            })) = ask
            {
                match so_far.may_still_read(at, reads) {
                    Ok(left) => (*most_requests, *within_ms) = left,
                    Err(why) => {
                        *is_read = false;
                        *ask = Err(why);
                    }
                }
                at += 1;
            }
        }
        let going = items.into_iter().map(async |(is_read, ask)| match ask {
            Ok(ask) => {
                let began = is_read.then(Instant::now);
                let got = host(ask).await;
                let elapsed = began.map_or(Duration::ZERO, |start| start.elapsed());
                (is_read, elapsed, got)
            }
            Err(why) => (is_read, Duration::ZERO, Err(why)),
        });
        let got = join_all(going).await;
        let http_elapsed = got
            .iter()
            .filter(|(is_read, ..)| *is_read)
            .map(|(_, elapsed, _)| *elapsed)
            .max()
            .unwrap_or(Duration::ZERO);
        so_far.has_read_for += http_elapsed;
        got.into_iter()
            .map(|(is_read, _, res)| match is_read {
                true => so_far.has_read(res),
                false => res,
            })
            .collect()
    }

    fn may_ask(&self, call: &Call, words: &str, so_far: &mut SoFar) -> Result<Ask, String> {
        let ask: Ask =
            serde_json::from_str(words).map_err(|_| "this version of meh doesn't support that")?;
        if let Some(named) = ask.lacks(&self.is) {
            return Err(format!(
                "{} didn't declare this capability in plugin.json: {named}",
                self.id
            ));
        }
        if matches!(ask, Ask::Cache(_)) && self.is.api < SINCE_PAGES {
            return Err(format!("cache needs \"api\": {SINCE_PAGES}"));
        }
        if !ask.is_for(call) {
            return Err(match ask {
                Ask::Say(_) => "only a click can do that".to_owned(),
                _ => "it can't ask for that here".to_owned(),
            });
        }
        if ask.reaches_an_agent() && std::mem::replace(&mut so_far.has_told_an_agent, true) {
            return Err("a click can send one message, or start one thread".to_owned());
        }
        let posts = matches!(ask, Ask::Account(OfAccount::Post { .. }));
        if posts && std::mem::replace(&mut so_far.has_posted, true) {
            return Err("a click can post once".to_owned());
        }
        if matches!(ask, Ask::Http(_)) {
            so_far.http_calls += 1;
            if so_far.http_calls > MOST_HTTP_PER_CLICK {
                return Err(format!(
                    "a click can make at most {MOST_HTTP_PER_CLICK} HTTP requests"
                ));
            }
        }
        if let Ask::Account(OfAccount::Get {
            max_pages: Some(pages),
            ..
        }) = &ask
            && *pages == 0
        {
            return Err("get options.pages must be a positive integer".to_owned());
        }
        Ok(ask)
    }
}

struct Drew {
    said: String,
    drawn: Drawn,
}

fn has_nested_updated_ms(raw: &Value) -> bool {
    fn contains_updated_ms(value: &Value) -> bool {
        let Some(object) = value.as_object() else {
            return false;
        };
        if object.contains_key("updated_ms") {
            return true;
        }
        object
            .get("children")
            .and_then(Value::as_array)
            .is_some_and(|children| children.iter().any(contains_updated_ms))
    }

    raw.as_object()
        .and_then(|object| object.get("children"))
        .and_then(Value::as_array)
        .is_some_and(|children| children.iter().any(contains_updated_ms))
}

fn shown<T: DeserializeOwned>(said: &str) -> Result<T, String> {
    serde_json::from_str(said).map_err(|error| format!("meh can't show what it returned: {error}"))
}

#[cfg(test)]
mod api;
#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod contract;
#[cfg(test)]
mod schemas;
#[cfg(test)]
mod tests;
