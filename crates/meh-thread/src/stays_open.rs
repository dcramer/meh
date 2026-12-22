use meh_proto::thread::{Doing, Later, Summary, WaitsForYou};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaysOpen {
    Pinned,
    Restored,
    NeedsThePerson,
    Works,
    Waits,
    HasMore,
    HasOpenBelow,
}

impl fmt::Display for StaysOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pinned => "the person pinned it",
            Self::Restored => "the person restored it",
            Self::NeedsThePerson => "it waits for the person",
            Self::Works => "it's still at work",
            Self::Waits => "it waits for something, and then goes on",
            Self::HasMore => "something written to it hasn't reached its agent yet",
            Self::HasOpenBelow => "a thread below it is still open. Archive that one first",
        })
    }
}

#[must_use]
pub fn stays_open(summary: &Summary) -> Option<StaysOpen> {
    let now = summary.now();
    if summary.pinned {
        return Some(StaysOpen::Pinned);
    }
    if summary.restored {
        return Some(StaysOpen::Restored);
    }
    if now.needs.is_some() {
        return Some(StaysOpen::NeedsThePerson);
    }
    match now.doing {
        Doing::Working(_) | Doing::Starting => Some(StaysOpen::Works),
        Doing::Later(Later::AfterYou) => Some(StaysOpen::NeedsThePerson),
        Doing::Later(Later::Paused(pause)) if !pause.goes_on => Some(StaysOpen::NeedsThePerson),
        Doing::Later(_) => Some(StaysOpen::Waits),
        Doing::Over => {
            let is_held = summary
                .waits_for_you
                .is_some_and(WaitsForYou::needs_a_person);
            is_held.then_some(StaysOpen::NeedsThePerson)
        }
        Doing::Archived => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::{
            Archived, Awaited, BackgroundTask, Event, EventKind, ModelChoice, TurnEnd, Usage, Wait,
            WakeUp,
        },
        id::{MessageId, ProfileId, QuestionId, WaitId},
    };

    fn after(events: Vec<EventKind>) -> Summary {
        let created = EventKind::Created {
            title: "Child".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
        };
        let event = |(seq, kind)| Event {
            seq,
            at_ms: seq,
            kind,
        };
        let mut summary = Summary::start(&event((1, created))).unwrap();
        for event in (2..).zip(events).map(event) {
            summary.apply(&event).unwrap();
        }
        summary
    }

    fn ended() -> EventKind {
        EventKind::turn_finished(TurnEnd::Finished, Usage::default())
    }

    #[test]
    fn a_thread_stays_open_while_it_has_work_or_the_person_wants_it() {
        let asked = EventKind::Asked {
            id: QuestionId::made_at(1),
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        };
        let waits = EventKind::Waiting(Wait {
            id: WaitId::made_at(1),
            what: Awaited::Time,
            text: "an hour".into(),
            until_ms: 9,
        });
        let written = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device: None,
            queued: false,
            from: None,
        };
        let background = EventKind::Background {
            tasks: vec![BackgroundTask {
                id: "b1".into(),
                subject: "Tests".into(),
                since_ms: None,
                is_left: false,
                helper: None,
            }],
        };
        let wakes_up = EventKind::WakeUps {
            wake_ups: vec![WakeUp {
                id: "w1".into(),
                text: String::new(),
                at_ms: Some(9),
            }],
        };
        let paused = |auto_resume| EventKind::Paused {
            window: String::new(),
            until_ms: 9,
            auto_resume,
            tries_again: false,
            cut_off: None,
        };
        let pinned = EventKind::Pinned { pinned: true };
        let archived = || EventKind::archived(Archived::ByHand);
        let cases = [
            (vec![], None),
            (vec![EventKind::TurnStarted, ended()], None),
            (vec![archived()], None),
            (vec![EventKind::TurnStarted], Some(StaysOpen::Works)),
            (vec![ended(), written], Some(StaysOpen::Works)),
            (vec![ended(), background], Some(StaysOpen::Works)),
            (vec![waits], Some(StaysOpen::Waits)),
            (vec![wakes_up], Some(StaysOpen::Waits)),
            (vec![paused(true)], Some(StaysOpen::Waits)),
            (vec![paused(false)], Some(StaysOpen::NeedsThePerson)),
            (vec![asked], Some(StaysOpen::NeedsThePerson)),
            (vec![pinned], Some(StaysOpen::Pinned)),
            (
                vec![archived(), EventKind::Restored],
                Some(StaysOpen::Restored),
            ),
        ];
        for (events, expected) in cases {
            let summary = after(events.clone());
            assert_eq!(stays_open(&summary), expected, "{events:?}");
        }
        for (why, expected) in [
            (WaitsForYou::OutOfTurns, Some(StaysOpen::NeedsThePerson)),
            (WaitsForYou::YouStoppedIt, Some(StaysOpen::NeedsThePerson)),
            (WaitsForYou::AThreadStoppedIt, None),
            (WaitsForYou::Failed, None),
        ] {
            let mut summary = after(vec![EventKind::TurnStarted, ended()]);
            summary.waits_for_you = Some(why);
            assert_eq!(stays_open(&summary), expected, "{why:?}");
        }
    }
}
