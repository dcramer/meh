use super::{
    Endpoint, Fetch, Fetched, ForThread, Input, Listed, Open, PutAway, StartThread, SuggestionAct,
    ThreadCommand, ThreadNews, TurnPage,
    endpoint::{BeforeV2, File, Live, Means, endpoint},
    for_thread,
};
use crate::{answer::Request, search::Results};
use meh_proto::{
    content::Block,
    event::{Event, ModelChoice},
    extension::Tried,
    folder::{Look, Seen, Watched},
    id::{BlobId, DeviceId, MessageId, ProjectId, QuestionId, SuggestionId, ThreadId, WaitId},
    outline::Turn,
    ui::{Shown, Tab},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

const WITH_FILES: usize = 64 * 1024 * 1024;
const LONG: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsavedFolder {
    pub thread: ThreadId,
    #[serde(default)]
    pub uncommitted: bool,
    #[serde(default)]
    pub unpushed: u32,
}

impl UnsavedFolder {
    pub fn loses_no_more_than(&self, agreed: &Self) -> bool {
        self.thread == agreed.thread && (agreed.uncommitted || !self.uncommitted)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub most: u32,
    pub threads: Vec<ThreadId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadsThere {
    pub stale: BTreeSet<ThreadId>,
    pub unsaved: Vec<UnsavedFolder>,
    pub disk_bytes: u64,
    pub line: Option<Line>,
    pub branches: BTreeMap<ThreadId, String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hears_once: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub takes_files: bool,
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
    pub held: Option<Held>,
    pub is_stale: bool,
    pub unsaved: Option<UnsavedFolder>,
}

impl There {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

pub trait AsksAThread: Endpoint + Clone {
    type Command: Request + Into<ForThread>;

    fn thread(&self) -> ThreadId;

    fn command(self) -> Self::Command;
}

fn told<R: AsksAThread>(asked: &R) -> Option<BeforeV2> {
    let command: ForThread = asked.clone().command().into();
    Some(BeforeV2 {
        path: format!("/v1/threads/{}", asked.thread()),
        body: serde_json::to_value(command).ok(),
    })
}

macro_rules! asks_a_thread {
    (
        $request:ident: $method:ident $path:literal ($($field:ident),*), $scope:ident => $answer:ty,
        $command:ty: |$it:pat_param| $made:expr $(, at most $most:expr)?
    ) => {
        endpoint!($request: $method $path ($($field),*), $scope => $answer {
            $(const MOST: usize = $most;)?

            fn before_v2(&self) -> Option<BeforeV2> {
                told(self)
            }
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
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub after: Option<ThreadId>,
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

endpoint!(ListThreads: GET "/v2/threads" (), Read => ThreadList);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "EitherStarted")]
pub struct StartedThread {
    pub thread: ThreadId,
    pub device: Option<DeviceId>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EitherStarted {
    Started {
        thread: ThreadId,
        #[serde(default)]
        device: Option<DeviceId>,
    },
    BeforeV2(ThreadId),
}

impl From<EitherStarted> for StartedThread {
    fn from(either: EitherStarted) -> Self {
        let (thread, device) = match either {
            EitherStarted::Started { thread, device } => (thread, device),
            EitherStarted::BeforeV2(thread) => (thread, None),
        };
        Self { thread, device }
    }
}

endpoint!(StartThread: POST "/v2/threads" (), Operate => StartedThread {
    const MOST: usize = WITH_FILES;
    const MEANS: Means = Means::Made;

    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2 {
            path: "/v1/threads".to_owned(),
            body: serde_json::to_value(self).ok(),
        })
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowThread {
    pub thread: ThreadId,
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub turns: Option<usize>,
}

endpoint!(FollowThread: GET "/v2/threads/{thread}/events" (thread), Read => Live<ThreadNews> {
    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { thread, after, turns } = self;
        let turns = turns.map(|turns| format!("&turns={turns}"));
        let turns = turns.unwrap_or_default();
        let path = format!("/v1/threads/{thread}/events?after={after}&brief=true{turns}");
        Some(BeforeV2::read_at(&path))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListTurns {
    pub thread: ThreadId,
    #[serde(default)]
    pub before: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

endpoint!(ListTurns: GET "/v2/threads/{thread}/turns" (thread), Read => TurnPage {
    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { thread, before, limit } = self;
        let limit = limit.map(|limit| format!("limit={limit}"));
        let before = before.map(|before| format!("before={before}"));
        let asked: Vec<_> = limit.into_iter().chain(before).collect();
        let path = format!("/v1/threads/{thread}/turns?{}", asked.join("&"));
        Some(BeforeV2::read_at(&path))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTurn {
    pub thread: ThreadId,
    pub seq: u64,
}

endpoint!(ReadTurn: GET "/v2/threads/{thread}/turns/{seq}" (thread, seq), Read => Turn {
    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { thread, seq } = self;
        Some(BeforeV2::read_at(&format!("/v1/threads/{thread}/turns/{seq}")))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEvents {
    pub thread: ThreadId,
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub whole: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "EitherEvents")]
pub struct EventList {
    pub items: Vec<Event>,
    pub next: Option<u64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EitherEvents {
    List {
        items: Vec<Event>,
        #[serde(default)]
        next: Option<u64>,
    },
    BeforeV2(Vec<Event>),
}

impl From<EitherEvents> for EventList {
    fn from(either: EitherEvents) -> Self {
        let (items, next) = match either {
            EitherEvents::List { items, next } => (items, next),
            EitherEvents::BeforeV2(items) => (items, None),
        };
        Self { items, next }
    }
}

endpoint!(ListEvents: GET "/v2/threads/{thread}/log" (thread), Read => EventList {
    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { thread, after, limit, whole } = self;
        let limit = if *whole { Some(1) } else { *limit };
        let limit = limit.map(|limit| format!("&limit={limit}"));
        let limit = limit.unwrap_or_default();
        let path = format!("/v1/threads/{thread}/log?after={after}{limit}");
        Some(BeforeV2::read_at(&path))
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetBlob {
    pub thread: ThreadId,
    pub blob: BlobId,
}

endpoint!(GetBlob: GET "/v2/threads/{thread}/blobs/{blob}" (thread, blob), Read => File {
    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { thread, blob } = self;
        Some(BeforeV2::read_at(&format!("/v1/threads/{thread}/blobs/{blob}")))
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchThreads {
    #[serde(default)]
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

endpoint!(SearchThreads: GET "/v2/search" (), Read => Live<Results> {
    fn before_v2(&self) -> Option<BeforeV2> {
        let asked = serde_urlencoded::to_string(self).ok()?;
        Some(BeforeV2::read_at(&format!("/v1/search?{asked}")))
    }
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendMessage {
    pub thread: ThreadId,
    pub id: MessageId,
    pub content: Vec<Block>,
    #[serde(default)]
    pub seen: Option<u64>,
}

asks_a_thread!(
    SendMessage: POST "/v2/threads/{thread}/messages" (thread), Operate => (),
    ThreadCommand: |it| {
        let (id, from) = (Some(it.id), None);
        let (content, seen) = (it.content, it.seen);
        ThreadCommand::Send { id, content, from, seen }
    },
    at most WITH_FILES
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditMessage {
    pub thread: ThreadId,
    pub message: MessageId,
    pub content: Vec<Block>,
}

asks_a_thread!(
    EditMessage: PATCH "/v2/threads/{thread}/messages/{message}" (thread, message), Operate => (),
    ThreadCommand: |it| {
        let (message, content) = (it.message, it.content);
        ThreadCommand::Edit { message, content }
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
    ThreadCommand: |_| ThreadCommand::Interrupt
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
}

asks_a_thread!(
    ChooseModel: PUT "/v2/threads/{thread}/model" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::Choose { choice: it.choice }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameThread {
    pub thread: ThreadId,
    pub title: String,
}

asks_a_thread!(
    RenameThread: PUT "/v2/threads/{thread}/title" (thread), Operate => (),
    ThreadCommand: |it| ThreadCommand::Rename { title: it.title }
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
}

asks_a_thread!(
    DontResume: POST "/v2/threads/{thread}/dont-resume" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::DontResume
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
    ThreadCommand: |_| ThreadCommand::Archive { drop_folders: vec![] }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveAndDrop {
    pub thread: ThreadId,
    pub folders: Vec<UnsavedFolder>,
}

asks_a_thread!(
    ArchiveAndDrop: POST "/v2/threads/{thread}/archive-and-drop" (thread), Admin => PutAway,
    ThreadCommand: |it| ThreadCommand::Archive { drop_folders: it.folders },
    at most LONG
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    RestoreThread: POST "/v2/threads/{thread}/restore" (thread), Operate => (),
    ThreadCommand: |_| ThreadCommand::Restore
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteThread {
    pub thread: ThreadId,
}

asks_a_thread!(
    DeleteThread: DELETE "/v2/threads/{thread}" (thread), Admin => (),
    ThreadCommand: |_| ThreadCommand::Delete
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListUnsaved {
    pub thread: ThreadId,
}

asks_a_thread!(
    ListUnsaved: GET "/v2/threads/{thread}/unsaved" (thread), Admin => Vec<UnsavedFolder>,
    for_thread::UnsavedFolders: |_| for_thread::UnsavedFolders {}
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropFolder {
    pub thread: ThreadId,
}

asks_a_thread!(
    DropFolder: DELETE "/v2/threads/{thread}/folder" (thread), Admin => (),
    ThreadCommand: |_| ThreadCommand::DropFolder
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookInFolder {
    pub thread: ThreadId,
    pub look: Look,
}

asks_a_thread!(
    LookInFolder: POST "/v2/threads/{thread}/folder/look" (thread), Read => Seen,
    for_thread::LookInFolder: |it| for_thread::LookInFolder { look: it.look }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchFolder {
    pub thread: ThreadId,
    pub watched: Vec<Watched>,
}

asks_a_thread!(
    WatchFolder: POST "/v2/threads/{thread}/folder/watch" (thread), Admin => bool,
    for_thread::WatchFolder: |it| for_thread::WatchFolder { watched: it.watched },
    at most LONG
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FetchFromPort {
    pub thread: ThreadId,
    pub fetch: Fetch,
}

asks_a_thread!(
    FetchFromPort: POST "/v2/threads/{thread}/fetch" (thread), Admin => Fetched,
    for_thread::Fetch: |it| for_thread::Fetch { fetch: it.fetch },
    at most WITH_FILES
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListPanels {
    pub thread: ThreadId,
}

asks_a_thread!(
    ListPanels: GET "/v2/threads/{thread}/panels" (thread), Admin => Vec<Tab>,
    for_thread::Panels: |_| for_thread::Panels {}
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
    for_thread::Panel: |it| {
        let (panel, action) = (it.panel, it.action);
        for_thread::Panel { panel, action }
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
    for_thread::App: |it| {
        let (seq, index) = (it.seq, it.index);
        let (method, params) = (it.method, it.params);
        for_thread::App { seq, index, method, params }
    },
    at most WITH_FILES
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
    LetTrialRun: POST "/v2/threads/{thread}/trial/run" (thread), App => (),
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
    for_thread::SayTried: |it| for_thread::SayTried { tried: it.tried },
    at most LONG
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListScreens {
    pub thread: ThreadId,
    #[serde(default)]
    pub after: u64,
}

asks_a_thread!(
    ListScreens: GET "/v2/threads/{thread}/screens" (thread), Admin => Open,
    for_thread::SeeScreens: |it| for_thread::SeeScreens { after: it.after }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UseScreen {
    pub thread: ThreadId,
    pub by: String,
    pub id: String,
    pub inputs: Vec<Input>,
}

asks_a_thread!(
    UseScreen: POST "/v2/threads/{thread}/screens/{by}/{id}/input" (thread, by, id), Admin => Option<String>,
    for_thread::UseScreen: |it| {
        let (by, id, inputs) = (it.by, it.id, it.inputs);
        for_thread::UseScreen { by, id, inputs }
    },
    at most LONG
);
