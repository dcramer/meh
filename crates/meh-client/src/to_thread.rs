use crate::link::{Asked, Link};
use meh_link::api::threads::{
    ActOnSuggestion, AnswerQuestion, ArchiveAndDrop, ArchiveThread, CancelWait, ChooseModel,
    DeleteThread, DontResume, DropFolder, EditMessage, HoldMessage, KeepNote, KeepThread,
    LetTrialRun, MarkUnread, MoveMessage, PinThread, ReadThread, RemoveMessage, RenameThread,
    RestoreThread, StopTask, StopThread, StopTrial,
};
use meh_proto::id::ThreadId;

macro_rules! to_thread {
    ($($request:ident),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
        pub enum ToThread {
            $($request($request)),*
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
                    $(Self::$request(asked) => link.set(asked)),*
                }
            }
        }
    };
}

to_thread!(
    EditMessage,
    RemoveMessage,
    HoldMessage,
    MoveMessage,
    StopThread,
    StopTask,
    CancelWait,
    AnswerQuestion,
    ActOnSuggestion,
    ChooseModel,
    RenameThread,
    PinThread,
    KeepThread,
    DontResume,
    ReadThread,
    MarkUnread,
    ArchiveThread,
    ArchiveAndDrop,
    RestoreThread,
    DeleteThread,
    DropFolder,
    KeepNote,
    LetTrialRun,
    StopTrial,
);
