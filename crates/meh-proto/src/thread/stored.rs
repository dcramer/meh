use super::{ApplyError, HeldBy, Summary};
use crate::event::{CutOff, Event};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    pub running: bool,
    pub due: bool,
    pub tries_again: bool,
    pub cut_off: Option<CutOff>,
    pub held: Option<HeldBy>,
}

impl Summary {
    pub fn as_stored(&self) -> Stored {
        Stored {
            running: self.running,
            due: self.due,
            tries_again: self.tries_again,
            cut_off: self.cut_off,
            held: self.held,
        }
    }

    pub fn store_due(&mut self, due: bool) {
        self.due = due;
    }

    pub fn store_held(&mut self, held: Option<HeldBy>) {
        self.held = held;
    }

    pub fn not_created_yet(created: &Event, is_about_to_be: bool) -> Result<Self, ApplyError> {
        Ok(Self {
            seq: 0,
            due: is_about_to_be,
            ..Self::start(created)?
        })
    }
}
