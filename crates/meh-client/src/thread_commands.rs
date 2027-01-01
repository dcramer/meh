use crate::link::{Asked, Link};
use meh_link::api::{
    panel_unseen::MarkPanelSeen,
    threads::{
        ActOnSuggestion, AdoptThread, AnswerQuestion, ArchiveThread, BeginEdit, CancelWait,
        ChooseModel, ClearGoal, DeleteThread, DeleteThreadWithArtifacts, DetachThread,
        DismissQuestion, DontResume, EditGoal, EditMessage, InterruptThread, KeepNote, KeepThread,
        LeaveEdit, LetTrialRun, MarkUnread, MoveMessage, PinThread, ReadThread, RemoveMessage,
        RenameThread, RestoreThread, ResumeGoal, SendPaused, StopTask, StopThread, StopTrial,
    },
};
use meh_proto::{id::ThreadId, thread::Summary};
use serde::{Deserialize, Serialize};

macro_rules! to_thread {
    ($($(#[$meta:meta])* $request:ident),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum ToThread {
            $($(#[$meta])* $request($request)),*
        }

        $(impl From<$request> for ToThread {
            fn from(asked: $request) -> Self {
                Self::$request(asked)
            }
        })*

        impl ToThread {
            pub fn thread(&self) -> ThreadId {
                match self {
                    $(Self::$request(asked) => asked.thread),*
                }
            }

            #[expect(clippy::disallowed_methods, reason = "the board shows it")]
            pub fn send(self, link: &Link) -> Asked<()> {
                match self {
                    Self::BeginEdit(asked) => return link.ask_again(asked),
                    Self::LeaveEdit(asked) => return link.ask_again(asked),
                    Self::EditMessage(asked) => return link.ask_again(asked),
                    Self::RemoveMessage(asked) => return link.ask_again(asked),
                    _ => {}
                }
                match self {
                    $(Self::$request(asked) => link.set(asked)),*
                }
            }
        }
    };
}

to_thread!(
    EditMessage,
    RemoveMessage,
    BeginEdit,
    LeaveEdit,
    SendPaused,
    MoveMessage,
    StopThread,
    InterruptThread,
    StopTask,
    CancelWait,
    EditGoal,
    ResumeGoal,
    ClearGoal,
    AnswerQuestion,
    DismissQuestion,
    ActOnSuggestion,
    ChooseModel,
    RenameThread,
    DetachThread,
    AdoptThread,
    PinThread,
    KeepThread,
    DontResume,
    ReadThread,
    MarkUnread,
    ArchiveThread,
    RestoreThread,
    DeleteThread,
    DeleteThreadWithArtifacts,
    KeepNote,
    LetTrialRun,
    StopTrial,
    #[serde(rename = "see_in_panel")]
    MarkPanelSeen,
);

impl ToThread {
    pub fn waits(&self) -> bool {
        match self {
            Self::ChooseModel(_)
            | Self::RenameThread(_)
            | Self::DetachThread(_)
            | Self::AdoptThread(_)
            | Self::PinThread(_)
            | Self::KeepThread(_)
            | Self::ReadThread(_)
            | Self::MarkUnread(_)
            | Self::ArchiveThread(_)
            | Self::RestoreThread(_)
            | Self::DeleteThread(_)
            | Self::DeleteThreadWithArtifacts(_)
            | Self::KeepNote(_)
            | Self::CancelWait(_)
            | Self::EditGoal(_)
            | Self::ResumeGoal(_)
            | Self::ClearGoal(_)
            | Self::DismissQuestion(_)
            | Self::DontResume(_)
            | Self::LetTrialRun(_)
            | Self::StopTrial(_)
            | Self::MarkPanelSeen(_)
            | Self::InterruptThread(_)
            | Self::LeaveEdit(_) => true,
            Self::EditMessage(_)
            | Self::RemoveMessage(_)
            | Self::BeginEdit(_)
            | Self::SendPaused(_)
            | Self::MoveMessage(_)
            | Self::StopThread(_)
            | Self::StopTask(_)
            | Self::AnswerQuestion(_)
            | Self::ActOnSuggestion(_) => false,
        }
    }

    pub fn is_safe_twice(&self) -> bool {
        match self {
            Self::StopThread(_) | Self::AnswerQuestion(_) | Self::BeginEdit(_) => false,
            Self::ChooseModel(_)
            | Self::RenameThread(_)
            | Self::DetachThread(_)
            | Self::AdoptThread(_)
            | Self::PinThread(_)
            | Self::KeepThread(_)
            | Self::ReadThread(_)
            | Self::MarkUnread(_)
            | Self::ArchiveThread(_)
            | Self::RestoreThread(_)
            | Self::DeleteThread(_)
            | Self::DeleteThreadWithArtifacts(_)
            | Self::KeepNote(_)
            | Self::CancelWait(_)
            | Self::EditGoal(_)
            | Self::ResumeGoal(_)
            | Self::ClearGoal(_)
            | Self::DismissQuestion(_)
            | Self::DontResume(_)
            | Self::LetTrialRun(_)
            | Self::StopTrial(_)
            | Self::MarkPanelSeen(_)
            | Self::InterruptThread(_)
            | Self::LeaveEdit(_)
            | Self::EditMessage(_)
            | Self::RemoveMessage(_)
            | Self::SendPaused(_)
            | Self::MoveMessage(_)
            | Self::StopTask(_)
            | Self::ActOnSuggestion(_) => true,
        }
    }

    pub fn seen_in(self, summary: &Summary) -> Self {
        match self {
            Self::RenameThread(asked) => RenameThread {
                was: Some(summary.title.clone()),
                ..asked
            }
            .into(),
            Self::DetachThread(asked) => DetachThread {
                was: summary.parent,
                ..asked
            }
            .into(),
            Self::AdoptThread(asked) => AdoptThread {
                was: Some(summary.parent.into()),
                ..asked
            }
            .into(),
            Self::ChooseModel(asked) => ChooseModel {
                was: Some(summary.choice.clone()),
                ..asked
            }
            .into(),
            Self::DontResume(asked) => asked.seen_in(summary).into(),
            other => other,
        }
    }

    pub fn whatever_it_was(self) -> Self {
        match self {
            Self::RenameThread(asked) => RenameThread { was: None, ..asked }.into(),
            Self::DetachThread(asked) => DetachThread { was: None, ..asked }.into(),
            Self::AdoptThread(asked) => AdoptThread { was: None, ..asked }.into(),
            Self::ChooseModel(asked) => ChooseModel { was: None, ..asked }.into(),
            other => other,
        }
    }
}
