use meh_proto::id::{EditId, MessageId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[cfg(test)]
mod tests;

const ENDED_ONES_KNOWN: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Edits {
    pausing: BTreeMap<MessageId, BTreeSet<EditId>>,
    #[cfg_attr(feature = "typescript", ts(as = "Vec<EditId>"))]
    ended: VecDeque<EditId>,
}

impl Edits {
    pub fn pause(&self, message: MessageId) -> bool {
        self.pausing.contains_key(&message)
    }

    pub fn has_ended(&self, edit: EditId) -> bool {
        self.ended.contains(&edit)
    }

    pub fn begin(&mut self, message: MessageId, edit: EditId) {
        if !self.has_ended(edit) {
            self.pausing.entry(message).or_default().insert(edit);
        }
    }

    pub fn leave(&mut self, message: MessageId, edit: EditId, stays_paused: bool) {
        self.end(edit);
        if stays_paused {
            return;
        }
        if let Some(pausing) = self.pausing.get_mut(&message) {
            pausing.remove(&edit);
            if pausing.is_empty() {
                self.pausing.remove(&message);
            }
        }
    }

    pub fn send(&mut self, message: MessageId, edit: Option<EditId>) {
        self.pausing.remove(&message);
        edit.into_iter().for_each(|edit| self.end(edit));
    }

    pub fn forget(&mut self, message: MessageId) {
        self.pausing.remove(&message);
    }

    fn end(&mut self, edit: EditId) {
        if self.has_ended(edit) {
            return;
        }
        self.ended.push_back(edit);
        if self.ended.len() > ENDED_ONES_KNOWN {
            self.ended.pop_front();
        }
    }
}
