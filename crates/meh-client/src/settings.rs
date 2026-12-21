pub mod advanced;
#[cfg(test)]
mod tests;

use crate::link::{Asked, Link};
use meh_link::{
    api::{
        connectors::{ChangeConnector, RemoveConnector},
        exports::RemoveExport,
        members::{RemoveDevice, ReplaceDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        profiles::{GroupProfile, RemoveProfile, RenameProfile},
        projects::RemoveProject,
        settings::{Change, ChangeSettings},
    },
    client::ClientError,
    shared::{State, setting::CantSet},
};
use std::collections::VecDeque;

macro_rules! wanted {
    ($($request:ident),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Someone,
    Itself,
}

#[derive(Debug)]
pub struct Waiting {
    pub wanted: Wanted,
    pub by: By,
    pub failed: String,
    pub shown: Option<u64>,
}

#[derive(Debug, Default)]
pub struct Queue {
    all: VecDeque<Waiting>,
    last: u64,
    going: Option<u64>,
    is_resting: bool,
    is_older: bool,
}

#[derive(Debug)]
pub enum Went {
    Saved(Waiting),
    Refused(Waiting, ClientError),
    Waits,
}

impl Queue {
    pub fn add(&mut self, waiting: Waiting) {
        self.all.push_back(waiting);
    }

    pub fn is_for_an_older_gateway(&self) -> bool {
        self.is_older
    }

    pub fn takes(&self, by: By) -> bool {
        by == By::Someone || !self.is_older
    }

    pub fn send_next(&mut self) -> Option<(u64, Wanted)> {
        if self.going.is_some() || self.is_resting {
            return None;
        }
        let wanted = self.all.front()?.wanted.clone();
        self.last += 1;
        self.going = Some(self.last);
        Some((self.last, wanted))
    }

    pub fn went(&mut self, number: u64, answer: Result<(), ClientError>) -> Went {
        if self.going != Some(number) {
            return Went::Waits;
        }
        self.going = None;
        if let Err(error) = &answer {
            self.is_older |= is_an_older_gateways(error);
            if error.is_no_answer() || matches!(error, ClientError::Moved(_)) {
                self.is_resting = true;
                return Went::Waits;
            }
        }
        match (self.all.pop_front(), answer) {
            (Some(waiting), Ok(())) => Went::Saved(waiting),
            (Some(waiting), Err(error)) => Went::Refused(waiting, error),
            (None, _) => Went::Waits,
        }
    }

    pub fn goes_on(&mut self) {
        self.is_resting = false;
    }

    pub fn is_back(&mut self) {
        (self.is_resting, self.is_older) = (false, false);
    }

    pub fn is_waiting(&self) -> bool {
        !self.all.is_empty() && self.going.is_none()
    }

    pub fn start_over(&mut self) {
        let last = self.last;
        *self = Self {
            last,
            ..Self::default()
        };
    }
}

pub fn is_an_older_gateways(error: &ClientError) -> bool {
    match error {
        ClientError::OlderGateway { .. } => true,
        ClientError::Refused { code, .. } => code.needs_a_newer_gateway(),
        _ => false,
    }
}
