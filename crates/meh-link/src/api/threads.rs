use super::{
    Drew, Endpoint, Fetch, Fetched, Hidden, InTurn, Index, Input, Listed, Open, PutAway, Said,
    ScreenRef, StartThread, SuggestionAct, ThreadCommand, ThreadNews, ThreadRequest, Threads,
    TurnPage,
    artifacts::ArtifactDisposition,
    endpoint::{Live, Means, Passed, endpoint},
    thread_rpc,
};
use crate::{copy::sentence, rpc::RpcRequest, search::Results};
use meh_proto::{
    cached::Cached,
    compact_events::Turn,
    compat_serde::lenient_de,
    content::Block,
    event::{Event, ModelChoice, Sender},
    extension::Tried,
    folder::{Look, Seen, Watched},
    id::{
        ArtifactId, BlobId, ChatId, DeviceId, EditId, MessageId, ProjectId, QuestionId,
        SecretRequestId, SpaceId, SuggestionId, ThreadId, WaitId,
    },
    pr::PrDetail,
    shown_item::{ShownItem, ShownItemRef},
    text_search::{Matches, Needle},
    thread::{ActivityLog, Summary, ThreadTarget},
    ui::{Shown, Tab},
    widget::Widget,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{
    borrow::Borrow,
    collections::{BTreeMap, BTreeSet},
    str::FromStr,
};
use strum::{Display, VariantArray};

pub const NEWEST: usize = 5;
const MOST_LEFT: usize = 100;
pub const MOST_ALSO_PUSHED: usize = 8;
pub const MOST_SCREENS: usize = 100;
pub const MOST_LEVELS_BELOW: usize = 2;
const WITH_FILES: usize = 64 * 1024 * 1024;
const LONG: usize = 1024 * 1024;
const A_SECRET: usize = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub most: u32,
    pub threads: Vec<ThreadId>,
}

impl Line {
    pub fn holds(&self, thread: ThreadId) -> Option<Held> {
        let ahead = self.threads.iter().position(|it| *it == thread)?;
        let most = self.most;
        Some(Held::Limit { most, ahead })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pushed {
    pub commit: String,
    pub turn: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Left {
    pub id: String,
    pub name: String,
    pub port: Option<u16>,
    pub since_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadsThere {
    pub disk_bytes: u64,
    pub line: Option<Line>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tells_of_each: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hears_once: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub streams_files: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub makes_previews: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub makes_light: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub streams_video: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_edits: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hears_of_others: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub follows_several_prs: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub starts_in_others: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sets_parents: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keeps_goals: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub runs_goal_actions: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pauses_goals: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_chats: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_replies: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_artifact_messages: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_artifact_starts: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_artifact_diagnostics: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub runs_unattended: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeardPr {
    pub pr: Box<Cached<PrDetail>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub looked_for: BTreeMap<ThreadId, Vec<WaitId>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlsoPushed {
    pub branch: String,
    #[serde(flatten)]
    pub is: Pushed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Held {
    Away,
    Limit { most: u32, ahead: usize },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct There {
    #[serde(deserialize_with = "lenient_de::if_known")]
    pub held: Option<Held>,
    pub is_stale: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Left>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pushed: Option<Pushed>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_pushed: Vec<AlsoPushed>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub newest: Vec<ShownItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub screens: Vec<ScreenRef>,
}

impl There {
    pub fn in_short(mut self) -> Self {
        self.left.truncate(MOST_LEFT);
        self.also_pushed.truncate(MOST_ALSO_PUSHED);
        self.newest.truncate(NEWEST);
        self.screens.truncate(MOST_SCREENS);
        self
    }

    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

pub trait AsksAThread: Endpoint + Clone {
    type Command: RpcRequest + Into<ThreadRequest>;

    fn thread(&self) -> ThreadId;

    fn command(self) -> Self::Command;
}

macro_rules! asks_a_thread {
    (
        $request:ident: $method:ident $path:literal ($($field:ident),*), $scope:ident => $answer:ty,
        $command:ty: |$it:pat_param| $made:expr $(, at most $most:expr)?
    ) => {
        endpoint!($request: $method $path ($($field),*), $scope => $answer {
            $(const MOST: usize = $most;)?
        });

        impl AsksAThread for $request {
            type Command = $command;

            fn thread(&self) -> ThreadId {
                self.thread
            }

            fn command(self) -> $command {
                let $it = self;
                $made
            }
        }
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListThreads {
    #[serde(default)]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatId>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub after: Option<ThreadId>,
    #[serde(default)]
    pub knows_spaces: bool,
    #[serde(default)]
    pub knows_chats: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ListedThread {
    pub thread: ThreadId,
    #[serde(flatten)]
    pub listed: Listed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThreadList {
    pub items: Vec<ListedThread>,
    #[serde(default)]
    pub next: Option<ThreadId>,
}

pub fn only_target(project: Option<ProjectId>, chat: Option<ChatId>) -> Option<ThreadTarget> {
    chat.map(ThreadTarget::Chat)
        .or(project.map(ThreadTarget::Project))
}

impl ListThreads {
    pub fn target(&self) -> Option<ThreadTarget> {
        only_target(self.project, self.chat)
    }
}

endpoint!(ListThreads: GET "/v2/threads" (), Read => ThreadList);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadsFound {
    pub threads: Threads,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetThread {
    pub thread: ThreadId,
    #[serde(default)]
    pub knows_spaces: bool,
    #[serde(default)]
    pub knows_chats: bool,
}

endpoint!(GetThread: GET "/v2/threads/{thread}" (thread), Read => ThreadsFound);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedThread {
    pub thread: ThreadId,
    #[serde(default)]
    pub device: Option<DeviceId>,
}

endpoint!(StartThread: POST "/v2/threads" (), Operate => StartedThread {
    const MOST: usize = WITH_FILES;
    const MEANS: Means = Means::Made;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowThread {
    pub thread: ThreadId,
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub turns: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub widgets: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widgets_after: Option<u64>,
}

endpoint!(FollowThread: GET "/v2/threads/{thread}/events" (thread), Read => Live<ThreadNews>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListTurns {
    pub thread: ThreadId,
    #[serde(default)]
    pub before: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub widgets: bool,
}

endpoint!(ListTurns: GET "/v2/threads/{thread}/turns" (thread), Read => TurnPage);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTurn {
    pub thread: ThreadId,
    pub seq: u64,
}

endpoint!(ReadTurn: GET "/v2/threads/{thread}/turns/{seq}" (thread, seq), Read => Turn);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTrail {
    pub thread: ThreadId,
}

endpoint!(ReadTrail: GET "/v2/threads/{thread}/trail" (thread), Read => ActivityLog);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListThings {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ShownItemRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl ListThings {
    pub const MOST: usize = 100;

    pub fn newest(thread: ThreadId) -> Self {
        Self {
            thread,
            words: String::new(),
            before: None,
            limit: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThingPage {
    pub items: Vec<ShownItem>,
    pub total: usize,
    #[serde(default)]
    pub next: Option<ShownItemRef>,
}

endpoint!(ListThings: GET "/v2/threads/{thread}/things" (thread), Read => ThingPage);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindInThread {
    pub thread: ThreadId,
    pub words: String,
    #[serde(default)]
    pub after: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundInThread {
    pub matches: Vec<Matches>,
    pub through: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_cut: bool,
}

impl FoundInThread {
    pub const MOST: usize = 2000;

    pub fn among<E>(
        words: &str,
        newest_first: impl Iterator<Item = Result<impl Borrow<Event>, E>>,
    ) -> Result<Self, E> {
        let mut found = Self::default();
        let Some(mut finder) = Needle::new(words).map(Needle::newest_first) else {
            return Ok(found);
        };
        for event in newest_first {
            let event = event?;
            let event = event.borrow();
            found.through = found.through.max(event.seq);
            found.matches.extend(finder.look(event));
            if found.matches.len() >= Self::MOST {
                found.is_cut = true;
                break;
            }
        }
        found.matches.reverse();
        Ok(found)
    }
}

endpoint!(FindInThread: GET "/v2/threads/{thread}/find" (thread), Read => FoundInThread);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEvents {
    pub thread: ThreadId,
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub whole: bool,
    #[serde(default)]
    pub widgets: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EventList {
    #[serde(deserialize_with = "lenient_de::events")]
    pub items: Vec<Event>,
    #[serde(default)]
    pub next: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        with = "meh_proto::widget::by_seq"
    )]
    pub widgets: BTreeMap<u64, Widget>,
}

endpoint!(ListEvents: GET "/v2/threads/{thread}/log" (thread), Read => EventList);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetBlob {
    pub thread: ThreadId,
    pub blob: BlobId,
    #[serde(default)]
    pub from: u64,
    #[serde(default)]
    pub mark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<u64>,
}

endpoint!(GetBlob: GET "/v2/threads/{thread}/blobs/{blob}" (thread, blob), Read => Passed);

#[derive(
    Clone, Copy, Debug, Display, PartialEq, Eq, Hash, Serialize, Deserialize, VariantArray,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Version {
    Preview,
    Light,
}

impl FromStr for Version {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut all = Self::VARIANTS.iter().copied();
        let found = all.find(|its| its.to_string() == text);
        found.ok_or_else(|| format!("there's no version “{text}” of a file"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetVersion {
    pub thread: ThreadId,
    pub blob: BlobId,
    pub version: Version,
    #[serde(default)]
    pub from: u64,
    #[serde(default)]
    pub mark: String,
}

endpoint!(GetVersion: GET "/v2/threads/{thread}/blobs/{blob}/{version}" (thread, blob, version), Read => Passed);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Project,
    Chat,
    Space,
}

impl TargetKind {
    pub fn matches(self, target: ThreadTarget) -> bool {
        match self {
            Self::Project => target.project().is_some(),
            Self::Chat => target.is_chat(),
            Self::Space => target.space().is_some(),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Chat => "chat",
            Self::Space => "space",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchThreads {
    #[serde(default)]
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TargetKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_spaces: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_chats: bool,
}

impl SearchThreads {
    pub fn target(&self) -> Option<ThreadTarget> {
        self.space
            .map(ThreadTarget::Space)
            .or_else(|| only_target(self.project, self.chat))
    }

    pub fn matches_target(&self, target: ThreadTarget) -> bool {
        self.target().is_none_or(|only| target == only)
            && self.kind.is_none_or(|kind| kind.matches(target))
    }

    pub fn only_in(&mut self, target: Option<ThreadTarget>) {
        self.project = target.and_then(|its| its.project());
        self.chat = target.and_then(|its| its.chat());
        self.space = target.and_then(|its| its.space());
    }
}

endpoint!(SearchThreads: GET "/v2/search" (), Read => Live<Results>);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchTitles {
    #[serde(default)]
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_spaces: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_chats: bool,
}

impl SearchTitles {
    pub fn target(&self) -> Option<ThreadTarget> {
        only_target(self.project, self.chat)
    }
}

endpoint!(SearchTitles: GET "/v2/search/titles" (), Read => ThreadsFound);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotSent {
    #[serde(rename = "too_late")]
    LeftOver,
    Archived,
    Asked,
    MovedOn,
    Taken,
    Held,
    Alone,
    WriterRemoved,
    Refused(String),
    #[serde(other)]
    Unknown,
}

impl NotSent {
    fn in_an_app<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Self>, D::Error> {
        lenient_de::or(from, Some(Self::Unknown))
    }

    pub fn why(&self) -> String {
        match self {
            Self::LeftOver => "An older version of meh didn't send this message.".into(),
            Self::Archived => "This thread was archived.".into(),
            Self::Asked => "There's a question first.".into(),
            Self::MovedOn => "There's a newer message.".into(),
            Self::Taken => "The agent received this message before you edited it.".into(),
            Self::Held => "An earlier message wasn't sent.".into(),
            Self::Alone => "An earlier message was removed.".into(),
            Self::WriterRemoved => "The device that sent this message was removed.".into(),
            Self::Refused(why) => sentence(why),
            Self::Unknown => "This message couldn't be sent.".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldAnswer {
    pub question: QuestionId,
    pub answer: String,
    pub by: DeviceId,
    pub at_ms: u64,
    #[serde(default)]
    pub is_typed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldMessage {
    pub id: MessageId,
    pub thread: ThreadId,
    pub at_ms: u64,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Sender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<meh_proto::artifact::ArtifactMessageOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub edits: BTreeSet<EditId>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub paused_there: BTreeSet<EditId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_sent: Option<String>,
    #[serde(
        default,
        deserialize_with = "NotSent::in_an_app",
        skip_serializing_if = "Option::is_none"
    )]
    pub why: Option<NotSent>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub saw: BTreeSet<MessageId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_reworded: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_an_answer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<meh_proto::event::ReplyTo>,
}

impl HeldMessage {
    pub fn writer(&self) -> Option<DeviceId> {
        self.by.or(self.asked_by)
    }

    pub fn is_in_line(&self) -> bool {
        self.from.is_none() && self.artifact.is_none() && !self.was_an_answer
    }

    pub fn isnt_sent(&mut self, why: NotSent) {
        (self.not_sent, self.why) = (Some(why.why()), Some(why));
    }

    pub fn may_go(&mut self) {
        (self.not_sent, self.why) = (None, None);
    }
}

impl Index {
    pub fn running_on(&self, device: DeviceId) -> usize {
        let threads = self.threads.values();
        let running = threads.filter(|its| its.worker == device && its.status.is_running);
        running.count()
    }

    pub fn is_kept_back(&self, its: &HeldMessage) -> bool {
        let writer = its.writer().map(|by| self.state.devices.get(&by));
        writer.is_some_and(|by| by.is_none_or(|by| by.suspended.is_some()))
    }

    pub fn first_in_line(&self, thread: ThreadId) -> Option<&HeldMessage> {
        let mut all = self.held_messages.get(&thread)?.iter();
        let first = all.find(|its| its.why.is_none() && !self.is_kept_back(its))?;
        first.edits.is_empty().then_some(first)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendMessage {
    pub thread: ThreadId,
    pub id: MessageId,
    pub content: Vec<Block>,
    #[serde(default)]
    pub seen: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<meh_proto::event::ReplyTo>,
}

asks_a_thread!(
    SendMessage: POST "/v2/threads/{thread}/messages" (thread), Operate => (),
    ThreadCommand: |it| {
        let (id, from) = (Some(it.id), None);
        let (content, seen, reply_to) = (it.content, it.seen, it.reply_to.map(Box::new));
        ThreadCommand::Send { id, content, from, artifact: None, seen, saw: BTreeSet::new(), reply_to }
    },
    at most WITH_FILES
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditMessage {
    pub thread: ThreadId,
    pub message: MessageId,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EditId>,
}

asks_a_thread!(
    EditMessage: PATCH "/v2/threads/{thread}/messages/{message}" (thread, message), Operate => (),
    ThreadCommand: |it| {
        let (message, content, edit) = (it.message, it.content, it.edit);
        ThreadCommand::Edit { message, content, edit }
    },
    at most WITH_FILES
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveMessage {
    pub thread: ThreadId,
    pub message: MessageId,
}

asks_a_thread!(
    RemoveMessage: DELETE "/v2/threads/{thread}/messages/{message}" (thread, message), Operate => (),
    ThreadCommand: |it| ThreadCommand::Remove { message: it.message }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeginEdit {
    pub thread: ThreadId,
    pub message: MessageId,
    pub edit: EditId,
}

asks_a_thread!(
    BeginEdit: PUT "/v2/threads/{thread}/messages/{message}/edits/{edit}" (thread, message, edit), Operate => (),
    ThreadCommand: |it| ThreadCommand::BeginEdit { message: it.message, edit: it.edit }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaveEdit {
    pub thread: ThreadId,
    pub message: MessageId,
    pub edit: EditId,
}

asks_a_thread!(
    LeaveEdit: DELETE "/v2/threads/{thread}/messages/{message}/edits/{edit}" (thread, message, edit), Operate => (),
    ThreadCommand: |it| ThreadCommand::LeaveEdit { message: it.message, edit: it.edit }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendPaused {
    pub thread: ThreadId,
    pub message: MessageId,
}

asks_a_thread!(
    SendPaused: POST "/v2/threads/{thread}/messages/{message}/send" (thread, message), Operate => (),
    ThreadCommand: |it| ThreadCommand::SendPaused { message: it.message }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveMessage {
    pub thread: ThreadId,
    pub message: MessageId,
    #[serde(default)]
    pub before: Option<MessageId>,
}

asks_a_thread!(
    MoveMessage: POST "/v2/threads/{thread}/messages/{message}/move" (thread, message), Operate => (),
    ThreadCommand: |it| {
        let (message, before) = (it.message, it.before);
        ThreadCommand::Move { message, before }
    }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    StopThread: POST "/v2/threads/{thread}/stop" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::Stop
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterruptThread {
    pub thread: ThreadId,
    #[serde(default)]
    pub messages: Vec<MessageId>,
    #[serde(default)]
    pub keeps_what_runs: bool,
}

asks_a_thread!(
    InterruptThread: PUT "/v2/threads/{thread}/interrupt" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::InterruptTurn {
        messages: it.messages,
        keeps_what_runs: it.keeps_what_runs,
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopTask {
    pub thread: ThreadId,
    pub task: String,
}

asks_a_thread!(
    StopTask: DELETE "/v2/threads/{thread}/tasks/{task}" (thread, task), Operate => (),
    ThreadCommand: |it| ThreadCommand::StopTask { task: it.task }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelWait {
    pub thread: ThreadId,
    pub wait: WaitId,
}

asks_a_thread!(
    CancelWait: DELETE "/v2/threads/{thread}/waits/{wait}" (thread, wait), Operate => (),
    ThreadCommand: |it| ThreadCommand::CancelWait { wait: it.wait }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditGoal {
    pub thread: ThreadId,
    pub goal: MessageId,
    pub text: String,
}

asks_a_thread!(
    EditGoal: PUT "/v2/threads/{thread}/goals/{goal}" (thread, goal), Operate => (),
    ThreadCommand: |it| ThreadCommand::EditGoal { goal: it.goal, text: it.text }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeGoal {
    pub thread: ThreadId,
    pub goal: MessageId,
}

asks_a_thread!(
    ResumeGoal: POST "/v2/threads/{thread}/goals/{goal}/resume" (thread, goal), Operate => (),
    ThreadCommand: |it| ThreadCommand::ResumeGoal { goal: it.goal }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearGoal {
    pub thread: ThreadId,
    pub goal: MessageId,
}

asks_a_thread!(
    ClearGoal: DELETE "/v2/threads/{thread}/goals/{goal}" (thread, goal), Operate => (),
    ThreadCommand: |it| ThreadCommand::ClearGoal { goal: it.goal }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerQuestion {
    pub thread: ThreadId,
    pub question: QuestionId,
    pub answer: String,
}

asks_a_thread!(
    AnswerQuestion: POST "/v2/threads/{thread}/questions/{question}/answer" (thread, question), Operate => (),
    ThreadCommand: |it| {
        let (question, answer) = (it.question, it.answer);
        ThreadCommand::Answer { question, answer }
    },
    at most LONG
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissQuestion {
    pub thread: ThreadId,
    pub question: QuestionId,
}

asks_a_thread!(
    DismissQuestion: DELETE "/v2/threads/{thread}/questions/{question}" (thread, question), Operate => (),
    ThreadCommand: |it| ThreadCommand::DismissQuestion { question: it.question }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GiveSecret {
    pub thread: ThreadId,
    pub request: SecretRequestId,
    pub value: Option<Hidden>,
}

asks_a_thread!(
    GiveSecret: POST "/v2/threads/{thread}/secrets/{request}" (thread, request), Operate => (),
    ThreadCommand: |it| {
        let (request, value) = (it.request, it.value);
        ThreadCommand::GiveSecret { request, value }
    },
    at most A_SECRET
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActOnSuggestion {
    pub thread: ThreadId,
    pub suggestion: SuggestionId,
    pub act: SuggestionAct,
}

asks_a_thread!(
    ActOnSuggestion: POST "/v2/threads/{thread}/suggestions/{suggestion}" (thread, suggestion), Operate => (),
    ThreadCommand: |it| {
        let (suggestion, act) = (it.suggestion, it.act);
        ThreadCommand::Suggestion { suggestion, act }
    }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChooseModel {
    pub thread: ThreadId,
    pub choice: ModelChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<ModelChoice>,
}

asks_a_thread!(
    ChooseModel: PUT "/v2/threads/{thread}/model" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::Choose { choice: it.choice }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameThread {
    pub thread: ThreadId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

asks_a_thread!(
    RenameThread: PUT "/v2/threads/{thread}/title" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::Rename { title: it.title }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestTitle {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestedTitle {
    pub title: String,
}

asks_a_thread!(
    SuggestTitle: POST "/v2/threads/{thread}/title/suggest" (thread), Operate => SuggestedTitle,
    thread_rpc::SuggestTitle: |it| thread_rpc::SuggestTitle { current: it.current }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetachThread {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<ThreadId>,
}

asks_a_thread!(
    DetachThread: POST "/v2/threads/{thread}/detach" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::SetParent { parent: None }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviousParent {
    TopLevel,
    Thread(ThreadId),
}

impl From<Option<ThreadId>> for PreviousParent {
    fn from(parent: Option<ThreadId>) -> Self {
        parent.map_or(Self::TopLevel, Self::Thread)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptThread {
    pub thread: ThreadId,
    pub parent: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<PreviousParent>,
}

asks_a_thread!(
    AdoptThread: POST "/v2/threads/{thread}/adopt" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::SetParent {
        parent: Some(Sender { thread: it.parent, title: String::new() }),
    }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinThread {
    pub thread: ThreadId,
    pub pinned: bool,
}

asks_a_thread!(
    PinThread: PUT "/v2/threads/{thread}/pinned" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::Pin { pinned: it.pinned }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    KeepThread: POST "/v2/threads/{thread}/keep" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::Keep
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DontResume {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
}

impl DontResume {
    pub fn seen_in(self, summary: &Summary) -> Self {
        let now = || summary.pause().map(|pause| pause.until_ms);
        Self {
            until_ms: self.until_ms.or_else(now),
            ..self
        }
    }
}

asks_a_thread!(
    DontResume: POST "/v2/threads/{thread}/dont-resume" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::DontResume { until_ms: it.until_ms }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadThread {
    pub thread: ThreadId,
    pub upto: u64,
}

asks_a_thread!(
    ReadThread: POST "/v2/threads/{thread}/read" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::Read { upto: it.upto }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkUnread {
    pub thread: ThreadId,
}

asks_a_thread!(
    MarkUnread: POST "/v2/threads/{thread}/unread" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::Unread
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    ArchiveThread: POST "/v2/threads/{thread}/archive" (thread), Operate => PutAway,
    ThreadCommand: |_| ThreadCommand::Archive
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    RestoreThread: POST "/v2/threads/{thread}/restore" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::Restore
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpireThreads {
    pub device: DeviceId,
    pub archived_at_ms: BTreeMap<ThreadId, u64>,
}

impl ExpireThreads {
    pub const MOST_THREADS: usize = 200;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftAlone {
    #[serde(default)]
    pub why: BTreeMap<ThreadId, String>,
}

endpoint!(ExpireThreads: POST "/v2/expired-threads" (), Admin => LeftAlone);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteThreads {
    pub device: DeviceId,
    pub archived_at_ms: BTreeMap<ThreadId, u64>,
}

endpoint!(DeleteThreads: POST "/v2/deleted-threads" (), Admin => LeftAlone {
    const MOST: usize = 256 * 1024;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteThreadsWithArtifacts {
    pub device: DeviceId,
    pub archived_at_ms: BTreeMap<ThreadId, u64>,
    pub disposition: ArtifactDisposition,
    #[serde(default)]
    pub expected_artifacts: BTreeSet<ArtifactId>,
}

endpoint!(DeleteThreadsWithArtifacts: POST "/v2/deleted-threads-with-artifacts" (), Admin => LeftAlone {
    const MOST: usize = 256 * 1024;
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PutAwayAs {
    #[default]
    Archived,
    Expired,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum First {
    #[default]
    Biggest,
    Oldest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListArchived {
    pub device: DeviceId,
    #[serde(default)]
    pub which: PutAwayAs,
    #[serde(default)]
    pub first: First,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub knows_spaces: bool,
    #[serde(default)]
    pub knows_chats: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedThread {
    pub thread: ThreadId,
    pub title: String,
    #[serde(flatten)]
    pub target: ThreadTarget,
    pub archived_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_a_sandbox: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub below: BTreeSet<ThreadId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchivedThreads {
    pub threads: Vec<ArchivedThread>,
    pub left_out: usize,
}

endpoint!(ListArchived:
    GET "/v2/devices/{device}/archived-threads" (device), Read => ArchivedThreads);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CountExpiring {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_expired_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired_days: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expiring {
    pub threads: usize,
}

endpoint!(CountExpiring: GET "/v2/expiring-threads" (), Read => Expiring);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    DeleteThread: DELETE "/v2/threads/{thread}" (thread), Admin => (),
    ThreadCommand: |_| ThreadCommand::Delete
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteThreadWithArtifacts {
    pub thread: ThreadId,
    pub disposition: ArtifactDisposition,
    #[serde(default)]
    pub expected_artifacts: BTreeSet<ArtifactId>,
}

asks_a_thread!(
    DeleteThreadWithArtifacts: POST "/v2/threads/{thread}/delete-with-artifacts" (thread), Admin => (),
    ThreadCommand: |_| ThreadCommand::Delete,
    at most 256 * 1024
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookInFolder {
    pub thread: ThreadId,
    pub look: Look,
}

asks_a_thread!(
    LookInFolder: POST "/v2/threads/{thread}/folder/look" (thread), Read => Seen,
    thread_rpc::LookInFolder: |it| thread_rpc::LookInFolder { look: it.look }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchFolder {
    pub thread: ThreadId,
    pub watched: Vec<Watched>,
}

asks_a_thread!(
    WatchFolder: POST "/v2/threads/{thread}/folder/watch" (thread), Admin => bool,
    thread_rpc::WatchFolder: |it| thread_rpc::WatchFolder { watched: it.watched },
    at most LONG
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FetchFromPort {
    pub thread: ThreadId,
    pub fetch: Fetch,
}

asks_a_thread!(
    FetchFromPort: POST "/v2/threads/{thread}/fetch" (thread), Admin => Fetched,
    thread_rpc::Fetch: |it| thread_rpc::Fetch { fetch: it.fetch },
    at most WITH_FILES
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListPanels {
    pub thread: ThreadId,
}

asks_a_thread!(
    ListPanels: GET "/v2/threads/{thread}/panels" (thread), Admin => Vec<Tab>,
    thread_rpc::Panels: |_| thread_rpc::Panels {}
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsePanel {
    pub thread: ThreadId,
    pub panel: String,
    #[serde(default)]
    pub action: Value,
}

asks_a_thread!(
    UsePanel: POST "/v2/threads/{thread}/panels/{panel}" (thread, panel), Admin => Shown,
    thread_rpc::Panel: |it| {
        let (panel, action) = (it.panel, it.action);
        thread_rpc::Panel { panel, action, at: Value::Null }
    },
    at most LONG
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallInlineApp {
    pub thread: ThreadId,
    pub seq: u64,
    pub index: usize,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

asks_a_thread!(
    CallInlineApp: POST "/v2/threads/{thread}/inline-app" (thread), Operate => Value,
    thread_rpc::App: |it| {
        let (seq, index) = (it.seq, it.index);
        let (method, params) = (it.method, it.params);
        thread_rpc::App { seq, index, method, params }
    },
    at most WITH_FILES
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenResource {
    pub thread: ThreadId,
    pub seq: u64,
    pub index: usize,
}

asks_a_thread!(
    OpenResource: POST "/v2/threads/{thread}/resource" (thread), Operate => meh_proto::folder::Place,
    thread_rpc::Resource: |it| {
        let (seq, index) = (it.seq, it.index);
        thread_rpc::Resource { seq, index }
    }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeepNote {
    pub thread: ThreadId,
    pub by: String,
    #[serde(default)]
    pub note: Value,
}

asks_a_thread!(
    KeepNote: PUT "/v2/threads/{thread}/notes/{by}" (thread, by), Admin => (),
    ThreadCommand: |it| {
        let (by, note) = (it.by, it.note);
        ThreadCommand::Note { by, note }
    },
    at most LONG
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetTrialRun {
    pub thread: ThreadId,
    pub mark: String,
}

asks_a_thread!(
    LetTrialRun: POST "/v2/threads/{thread}/trial/run" (thread), Admin => (),
    ThreadCommand: |it| ThreadCommand::LetRun { mark: it.mark }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopTrial {
    pub thread: ThreadId,
}

asks_a_thread!(
    StopTrial: DELETE "/v2/threads/{thread}/trial" (thread), Admin => (),
    ThreadCommand: |_| ThreadCommand::StopTrying
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SayTried {
    pub thread: ThreadId,
    pub tried: Tried,
}

asks_a_thread!(
    SayTried: POST "/v2/threads/{thread}/trial/result" (thread), Admin => (),
    thread_rpc::SayTried: |it| thread_rpc::SayTried { tried: it.tried },
    at most LONG
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListScreens {
    pub thread: ThreadId,
    #[serde(default)]
    pub after: u64,
}

asks_a_thread!(
    ListScreens: GET "/v2/threads/{thread}/screens" (thread), Read => Open,
    thread_rpc::SeeScreens: |it| thread_rpc::SeeScreens { after: it.after }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UseScreen {
    pub thread: ThreadId,
    pub by: String,
    pub id: String,
    pub inputs: Vec<Input>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_turn: Option<InTurn>,
}

asks_a_thread!(
    UseScreen: POST "/v2/threads/{thread}/screens/{by}/{id}/input" (thread, by, id), Operate => Option<Said>,
    thread_rpc::UseScreen: |it| {
        let (by, id, inputs, in_turn) = (it.by, it.id, it.inputs, it.in_turn);
        thread_rpc::UseScreen { by, id, inputs, in_turn }
    },
    at most LONG
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrewScreen {
    pub thread: ThreadId,
    pub by: String,
    pub id: String,
    #[serde(flatten)]
    pub drew: Drew,
}

asks_a_thread!(
    DrewScreen: POST "/v2/threads/{thread}/screens/{by}/{id}/drew" (thread, by, id), Read => (),
    thread_rpc::DrewScreen: |it| thread_rpc::DrewScreen { by: it.by, id: it.id, drew: it.drew }
);
