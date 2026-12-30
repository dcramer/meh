use super::{ApplyError, Summary, WaitsForYou};
use crate::event::{CutOff, Event};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersistedFlags {
    pub running: bool,
    pub due: bool,
    pub goes_on: bool,
    pub tries_again: bool,
    pub cut_off: Option<CutOff>,
}

impl Summary {
    pub fn as_stored(&self) -> PersistedFlags {
        PersistedFlags {
            running: self.running,
            due: self.due,
            goes_on: self.goes_on,
            tries_again: self.tries_again,
            cut_off: self.cut_off,
        }
    }

    pub fn store_due(&mut self, due: bool) {
        self.due = due;
    }

    pub fn store_waits_for_you(&mut self, why: Option<WaitsForYou>, at_ms: u64) {
        self.knows_since_when_its_held();
        self.waits_for_you = why;
        if self.asks_something() || self.sign_in.is_some() {
            return;
        }
        self.waiting_since_ms = why
            .filter(|why| why.is_news_to_you())
            .map(|_| self.waiting_since_ms.unwrap_or(at_ms));
    }

    pub fn not_created_yet(created: &Event, is_about_to_be: bool) -> Result<Self, ApplyError> {
        Ok(Self {
            seq: 0,
            due: is_about_to_be,
            ..Self::start(created)?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        event::{EventKind, ModelChoice},
        id::{MessageId, ProfileId},
    };

    const HELD: Option<WaitsForYou> = Some(WaitsForYou::OutOfTurns);

    fn thread() -> Summary {
        let kind = EventKind::Created {
            title: "New thread".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
        };
        let (seq, at_ms) = (1, 10);
        Summary::start(&Event { seq, at_ms, kind }).unwrap()
    }

    fn holds_after(summary: &mut Summary, kind: EventKind) -> Option<u64> {
        let seq = summary.seq + 1;
        let at_ms = seq * 10;
        summary.apply(&Event { seq, at_ms, kind }).unwrap();
        summary.store_waits_for_you(HELD, at_ms);
        summary.waiting_since_ms
    }

    #[test]
    fn a_thread_held_until_you_write_says_since_when_whatever_others_do() {
        let from_another = EventKind::UserMessage {
            id: MessageId::made_at(1),
            device: None,
            content: vec![],
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        };
        let read = EventKind::Unread {
            unread: false,
            because: None,
        };
        let mut summary = thread();
        summary.store_waits_for_you(HELD, 15);
        assert_eq!(holds_after(&mut summary, from_another), Some(15));
        assert_eq!(holds_after(&mut summary, read), Some(15));
        summary.store_waits_for_you(None, 90);
        assert_eq!(summary.waiting_since_ms, None);
    }

    #[test]
    fn one_held_by_an_older_version_is_held_since_it_was_last_active() {
        let title = "Another".into();
        let mut summary = thread();
        summary.waits_for_you = HELD;
        let renamed = EventKind::Renamed { title };
        assert_eq!(holds_after(&mut summary, renamed), Some(10));
    }
}
