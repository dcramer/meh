pub mod advanced;

use crate::link::{Asked, Link};
use meh_link::{
    api::{
        connectors::{ChangeConnector, RemoveConnector},
        exports::RemoveExport,
        members::{RemoveDevice, ReplaceDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        profiles::{GroupProfile, RemoveProfile, RenameProfile},
        projects::RemoveProject,
        settings::{Change, ChangeSettings},
        updates::UseChannel,
    },
    shared::{State, setting::CantSet},
};
use serde::{Deserialize, Serialize};

macro_rules! wanted {
    ($($request:ident),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Wanted {
            Changes(Vec<Change>),
            $($request($request)),*
        }

        $(impl From<$request> for Wanted {
            fn from(asked: $request) -> Self {
                Self::$request(asked)
            }
        })*

        impl Wanted {
            pub fn show(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
                match self {
                    Self::Changes(changes) => {
                        let mut changes = changes.iter();
                        changes.try_for_each(|change| state.show(change, now_ms))
                    }
                    $(Self::$request(asked) => state.show(asked, now_ms)),*
                }
            }

            #[expect(clippy::disallowed_methods, reason = "the queue sends it")]
            pub fn send(self, link: &Link) -> Asked<()> {
                match self {
                    Self::Changes(changes) => link.set(ChangeSettings { changes }),
                    $(Self::$request(asked) => link.set(asked)),*
                }
            }
        }
    };
}

wanted!(
    UseChannel,
    SuspendDevice,
    ResumeDevice,
    SettleQuestion,
    RemoveDevice,
    ReplaceDevice,
    RemoveProject,
    RenameProfile,
    GroupProfile,
    RemoveProfile,
    ChangeConnector,
    RemoveConnector,
    RemoveExport,
);

impl Wanted {
    pub fn seen_in(self, state: &State) -> Self {
        match self {
            Self::ResumeDevice(asked) => asked.seen_in(state).into(),
            Self::SettleQuestion(asked) => asked.seen_in(state).into(),
            other => other,
        }
    }
}

impl From<Change> for Wanted {
    fn from(change: Change) -> Self {
        Self::Changes(vec![change])
    }
}

impl From<Vec<Change>> for Wanted {
    fn from(changes: Vec<Change>) -> Self {
        Self::Changes(changes)
    }
}
