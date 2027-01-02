use super::{
    Drew, Fetched, Hidden, InTurn, Input, Open, PutAway, Said, SuggestionAct,
    permissions::{OutcomeReceipt, PermissionOutcome},
};
use crate::rpc::{RpcRequest, requests};
use meh_proto::{
    content::Block,
    event::{EventKind, EventOutcome, ModelChoice, ReplyTo, Sender, WaitEnd},
    excerpt,
    extension::Tried,
    folder::{Look, Place, Seen, Watched},
    goal::GoalEnd,
    id::{
        EditId, EventSubscriptionId, MessageId, PermissionId, QuestionId, SecretRequestId,
        SuggestionId, WaitId,
    },
    thread::Summary,
    ui::{Shown, Tab},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[serde(tag = "do", rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ThreadCommand {
    Send {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<MessageId>,
        content: Vec<Block>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Sender>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact: Option<meh_proto::artifact::ArtifactMessageOrigin>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<u64>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        saw: BTreeSet<MessageId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<Box<ReplyTo>>,
    },
    Edit {
        message: MessageId,
        content: Vec<Block>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edit: Option<EditId>,
    },
    Remove {
        message: MessageId,
    },
    BeginEdit {
        message: MessageId,
        edit: EditId,
    },
    LeaveEdit {
        message: MessageId,
        edit: EditId,
    },
    SendPaused {
        message: MessageId,
    },
    Move {
        message: MessageId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<MessageId>,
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
    StopTask {
        task: String,
    },
    #[serde(rename = "interrupt")]
    Stop,
    InterruptTurn {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        messages: Vec<MessageId>,
        #[serde(default)]
        keeps_what_runs: bool,
    },
    Answer {
        question: QuestionId,
        answer: String,
    },
    DismissQuestion {
        question: QuestionId,
    },
    GiveSecret {
        request: SecretRequestId,
        value: Option<Hidden>,
    },
    AnswerAsThread {
        question: QuestionId,
        answer: String,
        from: Sender,
    },
    Suggestion {
        suggestion: SuggestionId,
        act: SuggestionAct,
    },
    Choose {
        choice: ModelChoice,
    },
    Rename {
        title: String,
    },
    RenameAsThread {
        title: String,
        from: Sender,
    },
    SetParent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<Sender>,
    },
    DontResume {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_ms: Option<u64>,
    },
    Pin {
        pinned: bool,
    },
    Read {
        upto: u64,
    },
    Unread,
    Archive,
    ArchiveAsThread {
        from: Sender,
    },
    Expire {
        archived_at_ms: u64,
    },
    Restore,
    Keep,
    LetRun {
        mark: String,
    },
    StopTrying,
    Note {
        by: String,
        #[serde(default)]
        note: Value,
    },
    Delete,
}

impl RpcRequest for ThreadCommand {
    type Reply = Option<PutAway>;
}

impl ThreadCommand {
    pub fn changes(&self, summary: &Summary) -> Option<EventKind> {
        match self {
            Self::Pin { pinned } => {
                (summary.pinned != *pinned).then_some(EventKind::Pinned { pinned: *pinned })
            }
            Self::Rename { title } => {
                let title = excerpt::given(title)?;
                (summary.title != title).then(|| EventKind::Renamed {
                    title: title.to_owned(),
                })
            }
            Self::SetParent { parent } => {
                let is_new = summary.parent != parent.as_ref().map(|parent| parent.thread);
                is_new.then(|| EventKind::ParentChanged {
                    parent: parent.clone(),
                })
            }
            Self::Choose { choice } => {
                (summary.choice != *choice).then(|| EventKind::ModelChanged {
                    choice: choice.clone(),
                })
            }
            Self::Unread => {
                let is_new = summary.parent.is_none()
                    && summary.unread.is_none()
                    && summary.archived.is_none();
                is_new.then_some(EventKind::Unread {
                    unread: true,
                    because: None,
                })
            }
            Self::CancelWait { wait } => {
                let its = summary.waits.iter().find(|its| its.id == *wait)?;
                Some(EventKind::WaitOver {
                    id: *wait,
                    end: WaitEnd::Cancelled,
                    note: format!("Stopped waiting for {}.", its.text),
                    taken: None,
                })
            }
            Self::EditGoal { goal, text } => {
                let its = summary.goal.as_ref().filter(|its| its.id == *goal)?;
                let text = text.trim();
                (its.text != text).then(|| EventKind::GoalEdited {
                    id: *goal,
                    text: text.to_owned(),
                })
            }
            Self::ResumeGoal { goal } => {
                let its = summary.goal.as_ref().filter(|its| its.id == *goal)?;
                let is_held = its.stuck.is_some() || summary.waits_for_you.is_some();
                is_held.then_some(EventKind::GoalResumed { id: *goal })
            }
            Self::ClearGoal { goal } => summary.has_the_goal(*goal).then(|| EventKind::GoalOver {
                id: *goal,
                end: GoalEnd::Cleared,
                note: String::new(),
            }),
            Self::DismissQuestion { question } => {
                (summary.question == Some(*question)).then(|| EventKind::QuestionWithdrawn {
                    id: *question,
                    question: summary.asked.clone(),
                    dismissed: true,
                })
            }
            Self::DontResume { until_ms } => {
                let pause = summary.pause()?;
                let is_it = until_ms.is_none_or(|until_ms| until_ms == pause.until_ms);
                summary.wont_resume().filter(|_| is_it)
            }
            Self::Note { by, note } => {
                let kept = summary.notes.get(by).unwrap_or(&Value::Null);
                (kept != note).then(|| EventKind::Noted {
                    by: by.clone(),
                    note: note.clone(),
                })
            }
            _ => None,
        }
    }

    pub fn is_about_a_goal(&self) -> bool {
        matches!(
            self,
            Self::EditGoal { .. } | Self::ResumeGoal { .. } | Self::ClearGoal { .. }
        )
    }

    pub fn is_too_late(&self, summary: &Summary) -> bool {
        match self {
            Self::DontResume { until_ms } => {
                let now = summary.pause().map(|pause| pause.until_ms);
                now.is_none() || until_ms.is_some() && now != *until_ms
            }
            Self::Unread => summary.archived.is_some() || summary.parent.is_some(),
            Self::EditGoal { goal, .. } | Self::ResumeGoal { goal } => !summary.has_the_goal(*goal),
            _ => false,
        }
    }

    pub fn describe(&self) -> Option<&'static str> {
        Some(match self {
            Self::Send { .. } => "sent a message to",
            Self::Edit { .. } => "changed a queued message in",
            Self::Remove { .. } => "removed a queued message from",
            Self::BeginEdit { .. } => "began to edit a queued message in",
            Self::LeaveEdit { .. } => "left a queued message as it was in",
            Self::SendPaused { .. } => "sent a paused message in",
            Self::Move { .. } => "moved a queued message in",
            Self::CancelWait { .. } => "canceled a wait in",
            Self::EditGoal { .. } => "changed the goal of",
            Self::ResumeGoal { .. } => "resumed the goal of",
            Self::ClearGoal { .. } => "cleared the goal of",
            Self::StopTask { .. } => "stopped something in the background of",
            Self::Stop => "stopped",
            Self::InterruptTurn { .. } => "interrupted",
            Self::Answer { .. } | Self::AnswerAsThread { .. } => "answered",
            Self::DismissQuestion { .. } => "dismissed a question in",
            Self::GiveSecret { value: Some(_), .. } => "gave a secret to",
            Self::GiveSecret { value: None, .. } => "didn't give a secret to",
            Self::Suggestion { .. } => "acted on a suggestion in",
            Self::Choose { .. } => "changed the model of",
            Self::Rename { .. } | Self::RenameAsThread { .. } => "renamed",
            Self::SetParent { parent: Some(_) } => "adopted",
            Self::SetParent { parent: None } => "made top-level",
            Self::DontResume { .. } => "told not to resume",
            Self::Pin { pinned: true } => "pinned",
            Self::Pin { pinned: false } => "unpinned",
            Self::Archive | Self::ArchiveAsThread { .. } => "archived",
            Self::Expire { .. } => "expired",
            Self::Restore => "restored",
            Self::Keep => "kept",
            Self::LetRun { .. } => "agreed to run what's being tried in",
            Self::StopTrying => "stopped trying an extension in",
            Self::Note { .. } => "let an extension keep something in",
            Self::Delete => "deleted",
            Self::Read { .. } | Self::Unread => return None,
        })
    }
}

requests! {
    #[serde(
        tag = "do",
        rename_all = "snake_case",
        expecting = "a thread takes no such request, or a field of it is missing or wrong"
    )]
    pub enum ThreadRequest {
        Panels {} => Vec<Tab>;
        Panel { panel: String, action: Value, #[serde(default, skip_serializing_if = "Value::is_null")] at: Value } => Shown;
        App { seq: u64, index: usize, method: String, params: Value } => Value;
        Resource { seq: u64, index: usize } => Place;
        Fetch { fetch: super::Fetch } => Fetched;
        LookInFolder { look: Look } => Seen;
        WatchFolder { watched: Vec<Watched> } => bool;
        SeeScreens { after: u64 } => Open;
        UseScreen { by: String, #[serde(default)] id: String, inputs: Vec<Input>, #[serde(default, skip_serializing_if = "Option::is_none")] in_turn: Option<InTurn> } => Option<Said>;
        DrewScreen { by: String, id: String, drew: Drew } => ();
        SayTried { tried: Tried } => ();
        PermissionOver {
            permission: PermissionId,
            #[serde(default)]
            call: String,
            outcome: PermissionOutcome,
        } => OutcomeReceipt;
        EventHappened { wait: WaitId, outcome: EventOutcome } => super::events::EventReceipt;
        EventsArrived {
            subscription: EventSubscriptionId,
            connector: String,
            event: String,
            outcome: EventOutcome,
        } => super::events::EventReceipt;
        SuggestTitle {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            current: Option<String>,
        } => super::threads::SuggestedTitle;
        #[serde(untagged)]
        ThreadCommand;
    }
}

impl ThreadRequest {
    pub fn name(&self) -> &'static str {
        match self {
            Self::ThreadCommand(command) => command.into(),
            other => other.into(),
        }
    }

    pub fn method(&self) -> String {
        format!("thread/{}", self.name())
    }

    pub fn describe(&self) -> Option<String> {
        match self {
            Self::ThreadCommand(command) => command.describe().map(str::to_owned),
            Self::Panel(Panel { panel, action, .. }) if !action.is_null() => {
                Some(format!("used {panel} in"))
            }
            Self::App(_) => Some("used an inline app in".to_owned()),
            Self::Panels(_)
            | Self::Panel(_)
            | Self::Resource(_)
            | Self::Fetch(_)
            | Self::LookInFolder(_)
            | Self::WatchFolder(_)
            | Self::SeeScreens(_)
            | Self::UseScreen(_)
            | Self::DrewScreen(_)
            | Self::SayTried(_)
            | Self::PermissionOver(_)
            | Self::EventHappened(_)
            | Self::EventsArrived(_)
            | Self::SuggestTitle(_) => None,
        }
    }

    pub fn is_ongoing(&self) -> bool {
        matches!(self, Self::Panel(_) | Self::App(_))
    }
}
