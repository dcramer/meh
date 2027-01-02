use crate::{
    automations::AutomationFindingRow,
    client_state::Ended,
    conversation_status::OnPage,
    display_names::Names,
    hold_reason::Held,
    outbox::Item,
    permissions::{AwaitedSignInRow, PermissionRow},
    subthreads,
    task_output::Printed,
    theme::ThemePalette,
    unavailable::Absent,
    webview_inbound::{About, BlockRef, Place},
    workflow::WorkflowProgress,
};
use meh_link::api::ScreenRef;
use meh_proto::{
    content::Block,
    event::{Event, Live, Step},
    id::{MessageId, QuestionId, SecretRequestId, ThreadId},
    pr_card_view::PrCardView,
    text_search::Matches,
    widget::Widget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ConversationView {
    #[default]
    Transcript,
    Summary,
}

impl ConversationView {
    pub fn of(is_transcript: bool) -> Self {
        match is_transcript {
            true => Self::Transcript,
            false => Self::Summary,
        }
    }

    pub fn is_default(&self) -> bool {
        matches!(self, Self::Transcript)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Desktop,
    Mobile,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub platform: Platform,
    pub runs_pages: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AppReply {
    Result(#[cfg_attr(test, ts(type = "unknown"))] Value),
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Answering {
    pub question: QuestionId,
    pub text: String,
    pub waits: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Comes {
    Coming { part: f32, words: String },
    Stalled { part: f32, words: String },
    Here,
    Cleared,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BesideBlock {
    pub path: String,
    pub at: BlockRef,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct GalleryEntry {
    pub at: BlockRef,
    pub block: Block,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub path: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Tell"))]
#[serde(
    tag = "tell",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WebviewMessage<'a> {
    Start {
        token: &'a str,
        host: &'a Host,
        look: &'a ThemePalette,
        pace: f32,
        names: &'a Names,
    },
    Load {
        thread: ThreadId,
        summary: &'a OnPage,
        events: &'a [Event],
        place: Option<&'a Place>,
        sending: &'a [Item<'a>],
        pictures_here: &'a BTreeSet<String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        #[cfg_attr(test, ts(optional, type = "Record<string, Widget>"))]
        widgets: &'a BTreeMap<u64, Widget>,
        #[serde(default, skip_serializing_if = "ConversationView::is_default")]
        #[cfg_attr(test, ts(optional, as = "Option<ConversationView>"))]
        view: ConversationView,
    },
    ViewMode {
        view: ConversationView,
    },
    Only {
        thread: ThreadId,
        has_expired: bool,
        at: BlockRef,
        block: &'a Block,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        path: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        beside: Option<&'a [BesideBlock]>,
    },
    Gallery {
        thread: ThreadId,
        has_expired: bool,
        pictures: &'a [GalleryEntry],
        at: usize,
    },
    ViewPictures {
        pictures: &'a [GalleryEntry],
        at: usize,
    },
    ShowAt {
        at: usize,
    },
    Append {
        event: &'a Event,
        summary: &'a OnPage,
    },
    Older {
        events: &'a [Event],
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        #[cfg_attr(test, ts(optional, type = "Record<string, Widget>"))]
        widgets: &'a BTreeMap<u64, Widget>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
        complete: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        range: Option<(u64, u64)>,
    },
    Widgets {
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        #[cfg_attr(test, ts(optional, type = "Record<string, Widget>"))]
        widgets: &'a BTreeMap<u64, Widget>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
        complete: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        range: Option<(u64, u64)>,
    },
    Turn {
        seq: u64,
        events: Option<&'a [Event]>,
    },
    Step {
        seq: u64,
        step: Option<&'a Step>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        widget: Option<&'a Widget>,
    },
    Live {
        live: &'a Live,
    },
    Printed {
        task: &'a str,
        printed: &'a Printed,
    },
    Workflow {
        task: &'a str,
        progress: &'a WorkflowProgress,
    },
    Summary {
        summary: &'a OnPage,
    },
    Sending {
        messages: &'a [Item<'a>],
    },
    Made {
        thread: ThreadId,
        made: &'a [PrCardView],
    },
    Screens {
        thread: ThreadId,
        open: &'a [ScreenRef],
    },
    Subthreads {
        thread: ThreadId,
        now: &'a BTreeMap<ThreadId, subthreads::Now>,
    },
    Absent {
        thread: ThreadId,
        absent: Option<&'a Absent>,
    },
    Held {
        thread: ThreadId,
        held: Option<&'a Held>,
    },
    Permissions {
        thread: ThreadId,
        rows: &'a [PermissionRow],
    },
    AwaitedSignIns {
        thread: ThreadId,
        rows: &'a [AwaitedSignInRow],
    },
    AutomationFindings {
        thread: ThreadId,
        rows: &'a [AutomationFindingRow],
    },
    Look {
        look: &'a ThemePalette,
    },
    Names {
        names: &'a Names,
    },
    Computer {
        name: Option<&'a str>,
        is_offline: bool,
        local_host: Option<&'a str>,
        opens_ports: bool,
    },
    Inset {
        bottom: f32,
        joined: bool,
    },
    Strip {
        on: bool,
    },
    Refreshed,
    Choose {
        number: Option<usize>,
    },
    Answering {
        answer: Option<&'a Answering>,
    },
    Reply {
        text: &'a str,
    },
    Find {
        seq: u64,
        words: &'a [String],
    },
    OpenFind,
    FindWords {
        words: Option<&'a str>,
    },
    FindStep {
        older: bool,
    },
    Matches {
        words: &'a str,
        after: u64,
        matches: &'a [Matches],
        through: u64,
        is_cut: bool,
        note: Option<&'a str>,
    },
    Settled {
        about: About,
        message: Option<MessageId>,
        ended: Ended,
    },
    Media {
        file: &'a str,
        comes: &'a Comes,
    },
    Latest,
    CopyMessage,
    ReplyToMessage,
    Dismiss,
    SecretTold {
        request: SecretRequestId,
        error: Option<String>,
    },
    Frame {
        id: u64,
        address: Option<&'a str>,
    },
    AppReply {
        id: u64,
        reply: &'a AppReply,
    },
}

impl WebviewMessage<'_> {
    pub fn script(&self) -> Option<String> {
        match serde_json::to_string(self) {
            Ok(told) => Some(format!("meh.hear({told})")),
            Err(error) => {
                meh_telemetry::report!(error, "the conversation page couldn't be told something");
                None
            }
        }
    }
}
