use crate::thread_commands::ToThread;
use meh_link::{
    api::{
        HeldMessage, Hidden, ScreenRef, SuggestionAct,
        threads::{
            ActOnSuggestion, BeginEdit, CancelWait, ClearGoal, DismissQuestion, DontResume,
            EditGoal, EditMessage, InterruptThread, LeaveEdit, MoveMessage, RemoveMessage,
            ResumeGoal, SendPaused, StopTask,
        },
    },
    shared::ToolOwner,
};
use meh_proto::{
    content::{Block, reworded},
    event::{Event, EventKind, ReplyTo},
    id::{
        AutomationId, AutomationRunId, EditId, MessageId, PermissionId, QuestionId,
        SecretRequestId, SuggestionId, ThreadId, WaitId,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const CARRY_ON: &str = "Carry on where you left off.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BlockRef {
    pub seq: u64,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum GalleryItem {
    Block {
        #[serde(flatten)]
        at: BlockRef,
    },
    File {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        mime: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional, type = "number"))]
        bytes: Option<u64>,
    },
}

impl BlockRef {
    pub fn read(said: &str) -> Option<Self> {
        let (seq, index) = said.split_once('/')?;
        Some(Self {
            seq: seq.parse().ok()?,
            index: index.parse().ok()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum FrameOf {
    Card { at: BlockRef },
    Model,
    Mermaid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Place {
    pub key: String,
    pub offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Opens {
    Changes,
    Thread,
    File,
    Page,
    Attachment,
    Resource,
    Artifact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MediaIs {
    Preview,
    Original,
    Light,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Call"))]
#[serde(
    tag = "call",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WebviewCall {
    Answer {
        question: QuestionId,
        text: String,
        #[serde(default)]
        #[cfg_attr(test, ts(optional = nullable))]
        typed: Option<String>,
    },
    DismissQuestion {
        question: QuestionId,
    },
    ReviewPermission {
        permission: PermissionId,
    },
    DeclinePermission {
        permission: PermissionId,
    },
    ConnectAwaited {
        #[cfg_attr(test, ts(type = "string"))]
        owner: ToolOwner,
    },
    CancelAwaited {
        #[cfg_attr(test, ts(type = "string"))]
        owner: ToolOwner,
    },
    OpenAutomationRun {
        run_thread: ThreadId,
    },
    DiscussAutomationFinding {
        run: AutomationRunId,
    },
    DismissAutomationFinding {
        run: AutomationRunId,
    },
    PauseAutomation {
        automation: AutomationId,
    },
    EditAutomation {
        automation: AutomationId,
    },
    GiveSecret {
        request: SecretRequestId,
        #[cfg_attr(test, ts(type = "string | null"))]
        value: Option<Hidden>,
    },
    OpenPanel {
        name: Opens,
        detail: String,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        in_tab: Option<bool>,
    },
    OpenSubthreadThing {
        subthread: ThreadId,
        at: BlockRef,
        title: String,
        kind: meh_proto::shown_item::Kind,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        in_tab: Option<bool>,
    },
    OpenGallery {
        items: Vec<GalleryItem>,
        at: usize,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        in_tab: Option<bool>,
    },
    OpenScreen {
        screen: ScreenRef,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        in_tab: Option<bool>,
    },
    OpenLink {
        url: String,
        #[serde(default)]
        #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
        outside: bool,
    },
    DontResume,
    Resume,
    SignIn,
    TurnOn,
    EditMessage {
        message: MessageId,
        text: String,
    },
    RemoveMessage {
        message: MessageId,
    },
    BeginEdit {
        message: MessageId,
    },
    LeaveEdit {
        message: MessageId,
    },
    SendNow {
        message: MessageId,
    },
    TakeBack {
        message: MessageId,
    },
    MoveMessage {
        message: MessageId,
        before: Option<MessageId>,
    },
    Interrupt {
        messages: Vec<MessageId>,
        keeps_what_runs: bool,
    },
    CancelWait {
        wait: WaitId,
    },
    EditGoal {
        goal: MessageId,
        text: String,
    },
    ResumeGoal {
        goal: MessageId,
    },
    ClearGoal {
        goal: MessageId,
    },
    Suggestion {
        suggestion: SuggestionId,
        act: SuggestionAct,
    },
    ChangeLimit,
    StopTask {
        task: String,
    },
    Broke {
        kind: String,
        error: String,
        stack: String,
    },
    AskToFix {
        seq: u64,
    },
    Copy {
        text: String,
    },
    ReplyTo {
        reply_to: ReplyTo,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        snapshot: Option<String>,
    },
    GalleryAt {
        at: usize,
    },
    CopyBlock {
        block: BlockRef,
    },
    SaveBlock {
        block: BlockRef,
    },
    CopyFile {
        path: String,
    },
    SaveFile {
        path: String,
    },
    BringMedia {
        file: String,
        bytes: u64,
        again: bool,
    },
    LeaveMedia {
        file: String,
    },
    MediaDrawn {
        what: MediaIs,
        ms: f64,
        was_here: bool,
    },
    NeedEvents {
        after: u64,
    },
    NeedOlder {
        before: u64,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        until: Option<u64>,
    },
    NeedStep {
        seq: u64,
    },
    NeedTurn {
        seq: u64,
    },
    NeedMatches {
        words: String,
        after: u64,
    },
    Finding {
        finding: Finding,
    },
    SearchThreads {
        words: String,
    },
    Drawn {
        script: f64,
    },
    Place {
        place: Option<Place>,
    },
    Key {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    Released {
        key: String,
    },
    Closable {
        on: bool,
    },
    Queues {
        on: bool,
    },
    Strip {
        height: f32,
    },
    System {
        less_motion: bool,
    },
    Pressed,
    Entered,
    Refresh,
    Frame {
        id: u64,
        of: FrameOf,
    },
    LeaveFrame {
        id: u64,
    },
    App {
        id: u64,
        block: BlockRef,
        #[cfg_attr(
            test,
            ts(
                type = r#""tools/call" | "resources/read" | "ui/message" | "ui/update-model-context""#
            )
        )]
        method: String,
        #[cfg_attr(test, ts(type = "unknown"))]
        params: Value,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Finding {
    pub words: String,
    pub says: String,
    pub can_step: bool,
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum About {
    Edit,
    Message,
    Place,
    Stop,
}

#[derive(Debug, PartialEq)]
pub enum Heard {
    Ready,
    Said(ThreadId, WebviewCall),
}

pub fn hear(message: Value, token: &str, open: Option<ThreadId>) -> Option<Heard> {
    if message["call"] == "ready" && message.get("token").is_none() {
        return Some(Heard::Ready);
    }
    if message["token"].as_str() != Some(token) {
        return None;
    }
    let from = message["thread"].as_str().and_then(|id| id.parse().ok());
    let from = from.or(open)?;
    match serde_json::from_value(message) {
        Ok(said) => Some(Heard::Said(from, said)),
        Err(error) => {
            meh_telemetry::report!(error, "the conversation page said something odd");
            None
        }
    }
}

pub fn decides(message: &Value) -> bool {
    WebviewCall::deserialize(message).is_ok_and(|said| said.decides())
}

impl WebviewCall {
    fn decides(&self) -> bool {
        match self {
            Self::Answer { .. }
            | Self::DismissQuestion { .. }
            | Self::GiveSecret { .. }
            | Self::DeclinePermission { .. }
            | Self::DismissAutomationFinding { .. }
            | Self::PauseAutomation { .. }
            | Self::DontResume
            | Self::Resume
            | Self::EditMessage { .. }
            | Self::RemoveMessage { .. }
            | Self::SendNow { .. }
            | Self::TakeBack { .. }
            | Self::MoveMessage { .. }
            | Self::Interrupt { .. }
            | Self::CancelWait { .. }
            | Self::EditGoal { .. }
            | Self::ResumeGoal { .. }
            | Self::ClearGoal { .. }
            | Self::Suggestion { .. }
            | Self::StopTask { .. }
            | Self::AskToFix { .. } => true,
            Self::ReviewPermission { .. }
            | Self::ConnectAwaited { .. }
            | Self::CancelAwaited { .. }
            | Self::OpenAutomationRun { .. }
            | Self::DiscussAutomationFinding { .. }
            | Self::EditAutomation { .. }
            | Self::OpenPanel { .. }
            | Self::OpenSubthreadThing { .. }
            | Self::OpenGallery { .. }
            | Self::OpenScreen { .. }
            | Self::OpenLink { .. }
            | Self::SignIn
            | Self::TurnOn
            | Self::BeginEdit { .. }
            | Self::LeaveEdit { .. }
            | Self::ChangeLimit
            | Self::Broke { .. }
            | Self::Copy { .. }
            | Self::ReplyTo { .. }
            | Self::GalleryAt { .. }
            | Self::CopyBlock { .. }
            | Self::SaveBlock { .. }
            | Self::CopyFile { .. }
            | Self::SaveFile { .. }
            | Self::BringMedia { .. }
            | Self::LeaveMedia { .. }
            | Self::MediaDrawn { .. }
            | Self::NeedEvents { .. }
            | Self::NeedOlder { .. }
            | Self::NeedStep { .. }
            | Self::NeedTurn { .. }
            | Self::NeedMatches { .. }
            | Self::Finding { .. }
            | Self::SearchThreads { .. }
            | Self::Drawn { .. }
            | Self::Place { .. }
            | Self::Key { .. }
            | Self::Released { .. }
            | Self::Closable { .. }
            | Self::Queues { .. }
            | Self::Strip { .. }
            | Self::System { .. }
            | Self::Pressed
            | Self::Entered
            | Self::Refresh
            | Self::Frame { .. }
            | Self::LeaveFrame { .. }
            | Self::App { .. } => false,
        }
    }

    pub fn tells(
        &self,
        thread: ThreadId,
        events: &[Event],
        held: &[HeldMessage],
        edit: Option<EditId>,
    ) -> Option<ToThread> {
        Some(match self {
            Self::DontResume => DontResume {
                thread,
                until_ms: None,
            }
            .into(),
            Self::Interrupt {
                messages,
                keeps_what_runs,
            } => InterruptThread {
                thread,
                messages: messages.clone(),
                keeps_what_runs: *keeps_what_runs,
            }
            .into(),
            Self::EditMessage { message, text } => {
                let existing = queued(events, *message).or_else(|| {
                    held.iter()
                        .find(|msg| msg.id == *message)
                        .map(|msg| msg.content.as_slice())
                })?;
                let (message, content) = (*message, reworded(existing, text));
                match content.is_empty() {
                    true => RemoveMessage { thread, message }.into(),
                    false => EditMessage {
                        thread,
                        message,
                        content,
                        edit,
                    }
                    .into(),
                }
            }
            Self::BeginEdit { message } => {
                let (message, edit) = (*message, edit?);
                BeginEdit {
                    thread,
                    message,
                    edit,
                }
                .into()
            }
            Self::LeaveEdit { message } => {
                let (message, edit) = (*message, edit?);
                LeaveEdit {
                    thread,
                    message,
                    edit,
                }
                .into()
            }
            Self::SendNow { message } => {
                let message = *message;
                SendPaused { thread, message }.into()
            }
            Self::RemoveMessage { message } => {
                let message = *message;
                RemoveMessage { thread, message }.into()
            }
            Self::MoveMessage { message, before } => {
                let (message, before) = (*message, *before);
                MoveMessage {
                    thread,
                    message,
                    before,
                }
                .into()
            }
            Self::CancelWait { wait } => {
                let wait = *wait;
                CancelWait { thread, wait }.into()
            }
            Self::EditGoal { goal, text } => {
                let (goal, text) = (*goal, text.clone());
                EditGoal { thread, goal, text }.into()
            }
            Self::ResumeGoal { goal } => {
                let goal = *goal;
                ResumeGoal { thread, goal }.into()
            }
            Self::ClearGoal { goal } => {
                let goal = *goal;
                ClearGoal { thread, goal }.into()
            }
            Self::DismissQuestion { question } => {
                let question = *question;
                DismissQuestion { thread, question }.into()
            }
            Self::Suggestion { suggestion, act } => {
                let (suggestion, act) = (*suggestion, *act);
                ActOnSuggestion {
                    thread,
                    suggestion,
                    act,
                }
                .into()
            }
            Self::StopTask { task } => {
                let task = task.clone();
                StopTask { thread, task }.into()
            }
            _ => return None,
        })
    }

    pub fn about(&self) -> Option<(About, Option<MessageId>)> {
        Some(match self {
            Self::BeginEdit { message } => (About::Edit, Some(*message)),
            Self::EditMessage { message, .. }
            | Self::RemoveMessage { message }
            | Self::SendNow { message }
            | Self::TakeBack { message } => (About::Message, Some(*message)),
            Self::MoveMessage { message, .. } => (About::Place, Some(*message)),
            Self::Interrupt { .. } => (About::Stop, None),
            _ => return None,
        })
    }

    pub fn message(&self, events: &[Event]) -> Option<Vec<Block>> {
        let text = match self {
            Self::Resume => CARRY_ON.to_owned(),
            Self::AskToFix { seq } => {
                let event = events.iter().find(|event| event.seq == *seq)?;
                let EventKind::PrChanged { pr, note } = &event.kind else {
                    return None;
                };
                let all = pr.needs_fixed().into_iter().filter_map(|status| {
                    Some(format!("- {}. {}", status.words(), status.how_to_fix()?))
                });
                let all: Vec<_> = all.collect();
                if all.is_empty() {
                    return None;
                }
                let number = pr.number;
                format!(
                    "{note}\n\nPlease fix pull request #{number}:\n{}",
                    all.join("\n")
                )
            }
            _ => return None,
        };
        Some(vec![Block::text(text)])
    }
}

fn queued(events: &[Event], message: MessageId) -> Option<&[Block]> {
    events.iter().rev().find_map(|event| match &event.kind {
        EventKind::UserMessage { id, content, .. } | EventKind::MessageEdited { id, content }
            if *id == message =>
        {
            Some(content.as_slice())
        }
        _ => None,
    })
}

pub fn has(events: &[Event], message: MessageId) -> bool {
    queued(events, message).is_some()
}

pub fn broke(kind: &str, error: &str, stack: &str) {
    tracing::error!(
        "exception.type" = kind,
        "exception.message" = error,
        "exception.stacktrace" = meh_pages::in_source(stack),
        "the conversation page broke"
    );
}

pub fn opens_outside(url: &str) -> bool {
    let schemes = ["https://", "http://", "mailto:"];
    schemes.iter().any(|scheme| url.starts_with(scheme))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        content::{Data, Looks},
        event::{Checks, PrState, PrStatus, PullRequest},
    };
    use serde_json::json;

    fn event(seq: u64, kind: EventKind) -> Event {
        Event {
            seq,
            at_ms: seq,
            kind,
        }
    }

    fn picture() -> Block {
        Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            looks: Looks::default(),
        }
    }

    fn sent(message: MessageId, content: Vec<Block>) -> EventKind {
        EventKind::UserMessage {
            id: message,
            content,
            device: None,
            queued: true,
            from: None,
            artifact: None,
            reply_to: None,
        }
    }

    #[test]
    fn only_a_message_with_the_token_counts() {
        let (open, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let link =
            |token: &str| json!({"token": token, "call": "openLink", "url": "https://x.dev"});
        let said = WebviewCall::OpenLink {
            url: "https://x.dev".into(),
            outside: false,
        };
        let without = json!({"call": "openLink", "url": "https://x.dev"});
        assert_eq!(hear(without, "secret", Some(open)), None);
        assert_eq!(hear(link("guess"), "secret", Some(open)), None);
        let heard = hear(link("secret"), "secret", Some(open));
        assert_eq!(heard, Some(Heard::Said(open, said.clone())));
        assert_eq!(hear(link("secret"), "secret", None), None);

        let mut from_another = link("secret");
        from_another["thread"] = json!(other);
        let heard = hear(from_another, "secret", Some(open));
        assert_eq!(heard, Some(Heard::Said(other, said)));
        let ready = hear(json!({"call": "ready"}), "secret", None);
        assert_eq!(ready, Some(Heard::Ready));
        let forged = json!({"call": "ready", "token": "guess"});
        assert_eq!(hear(forged, "secret", None), None);

        let open_run = json!({
            "token": "secret",
            "thread": open,
            "call": "openAutomationRun",
            "runThread": other,
        });
        assert_eq!(
            hear(open_run, "secret", Some(open)),
            Some(Heard::Said(
                open,
                WebviewCall::OpenAutomationRun { run_thread: other },
            ))
        );
    }

    #[test]
    fn a_queued_message_you_edit_keeps_its_pictures() {
        let (thread, message) = (ThreadId::made_at(1), MessageId::made_at(1));
        let edited = EventKind::MessageEdited {
            id: message,
            content: vec![Block::text("Look there"), picture()],
        };
        let events = [
            event(1, sent(message, vec![Block::text("Look")])),
            event(2, edited),
        ];
        let edits = |message, text: &str| {
            let text = text.to_owned();
            WebviewCall::EditMessage { message, text }.tells(thread, &events, &[], None)
        };
        let content = vec![picture(), Block::text("Look here")];
        let edit = |content| {
            let edit = EditMessage {
                thread,
                message,
                content,
                edit: None,
            };
            Some(edit.into())
        };
        assert_eq!(edits(message, " Look here "), edit(content));
        let content = vec![picture()];
        assert_eq!(edits(message, " "), edit(content));
        assert_eq!(edits(MessageId::made_at(2), "Look here"), None);
    }

    #[test]
    fn a_queued_message_without_anything_left_is_removed() {
        let (thread, message) = (ThreadId::made_at(1), MessageId::made_at(1));
        let events = [event(1, sent(message, vec![Block::text("Look")]))];
        let text = " ".to_owned();
        let told = WebviewCall::EditMessage { message, text }.tells(thread, &events, &[], None);
        assert_eq!(told, Some(RemoveMessage { thread, message }.into()));
    }

    #[test]
    fn asking_to_fix_a_pull_request_says_what_changed_there() {
        let pr = PullRequest {
            node: String::new(),
            title: String::new(),
            number: 12,
            url: "https://example.com/12".into(),
            state: PrState::Open,
            checks: Checks::Failing,
            changes_requested: false,
            status: PrStatus::of(PrState::Open, Checks::Failing, false),
        };
        let approved = "maria approved #12.".to_owned();
        let conflicts = PullRequest {
            status: PrStatus::Conflicts,
            ..pr.clone()
        };
        let merged = PullRequest {
            status: PrStatus::Merged,
            ..pr.clone()
        };
        let changed = |pr, note| EventKind::PrChanged { pr, note };
        let note = "Checks failed: lint".to_owned();
        let events = [
            event(3, changed(pr, note)),
            event(5, changed(conflicts, approved.clone())),
            event(6, changed(merged, approved)),
        ];
        let asks = |seq| WebviewCall::AskToFix { seq }.message(&events);
        let content = asks(3).expect("a message");
        let [Block::Text { text }] = &content[..] else {
            panic!("{content:?}");
        };
        assert!(text.starts_with("Checks failed: lint\n\n"), "{text}");
        assert!(text.contains("#12"), "{text}");
        assert!(text.contains("never skip a check"), "{text}");
        let content = asks(5).expect("a message");
        let [Block::Text { text }] = &content[..] else {
            panic!("{content:?}");
        };
        assert!(text.contains("Has conflicts. Bring the branch"), "{text}");
        assert!(text.contains("Checks failed. Fix only"), "{text}");
        assert_eq!((asks(4), asks(6)), (None, None));
    }

    #[test]
    fn only_addresses_for_a_browser_or_mail_leave_the_app() {
        for url in ["https://x.dev", "http://x.dev", "mailto:a@x.dev"] {
            assert!(opens_outside(url), "{url}");
        }
        for url in ["file:///etc/passwd", "javascript:alert(1)", "tel:112", ""] {
            assert!(!opens_outside(url), "{url}");
        }
    }
}
