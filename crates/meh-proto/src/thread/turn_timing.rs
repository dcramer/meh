use crate::event::{Event, EventKind};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Rest"))]
pub struct TurnPause {
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_you: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "UnderWay"))]
#[serde(default)]
pub struct ActiveTurn {
    pub began_ms: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub by_itself: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rests: Vec<TurnPause>,
}

impl ActiveTurn {
    fn rest(&mut self, from_ms: u64, for_you: bool) {
        if self.rests.last().is_none_or(|last| last.to_ms.is_some()) {
            self.rests.push(TurnPause {
                from_ms,
                to_ms: None,
                for_you,
            });
        }
    }

    pub fn go_on(&mut self, at_ms: u64) {
        let last = self.rests.last_mut();
        if let Some(open) = last.filter(|last| last.to_ms.is_none()) {
            open.to_ms = Some(at_ms);
        }
    }

    fn rests_for_you(&self) -> bool {
        let last = self.rests.last();
        last.is_some_and(|last| last.for_you && last.to_ms.is_none())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Pace"))]
#[serde(default)]
pub struct TurnTiming {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<ActiveTurn>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    you_wrote: bool,
}

impl TurnTiming {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    pub fn follow(&mut self, event: &Event) {
        let at_ms = event.at_ms;
        match (&event.kind, &mut self.turn) {
            (EventKind::TurnStarted, Some(turn)) => turn.go_on(at_ms),
            (EventKind::TurnStarted, None) => {
                self.turn = Some(ActiveTurn {
                    began_ms: at_ms,
                    by_itself: !std::mem::take(&mut self.you_wrote),
                    rests: vec![],
                });
            }
            (
                EventKind::Asked { blocks: true, .. } | EventKind::SignInNeeded { .. },
                Some(turn),
            ) => {
                turn.rest(at_ms, true);
            }
            (EventKind::Paused { .. }, Some(turn)) => turn.rest(at_ms, false),
            (
                EventKind::Answered { .. }
                | EventKind::QuestionWithdrawn {
                    dismissed: true, ..
                },
                Some(turn),
            ) if turn.rests_for_you() => turn.go_on(at_ms),
            (
                EventKind::Answered { from: None, .. }
                | EventKind::SecretGiven { .. }
                | EventKind::SecretDeclined { .. }
                | EventKind::UserMessage {
                    device: Some(_), ..
                },
                None,
            ) => self.you_wrote = true,
            (EventKind::TurnFinished { .. } | EventKind::Archived { .. }, _) => self.turn = None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        event::{Sender, TurnEnd, Usage},
        id::{DeviceId, MessageId, QuestionId, ThreadId},
    };

    fn after(events: impl IntoIterator<Item = (u64, EventKind)>) -> TurnTiming {
        let mut pace = TurnTiming::default();
        for (seq, (at_ms, kind)) in (1..).zip(events) {
            pace.follow(&Event { seq, at_ms, kind });
        }
        pace
    }

    fn asked(blocks: bool) -> EventKind {
        EventKind::Asked {
            id: QuestionId::made_at(1),
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks,
            offer: None,
        }
    }

    fn answered() -> EventKind {
        EventKind::Answered {
            id: QuestionId::made_at(1),
            answer: "This".into(),
            device: DeviceId::made_at(1),
            queued: false,
            from: None,
        }
    }

    fn answered_by_a_thread() -> EventKind {
        let mut its = answered();
        if let EventKind::Answered { from, .. } = &mut its {
            *from = Some(Sender {
                thread: ThreadId::made_at(1),
                title: "Parent".into(),
            });
        }
        its
    }

    fn wrote(device: Option<DeviceId>) -> EventKind {
        EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        }
    }

    fn paused() -> EventKind {
        EventKind::Paused {
            window: String::new(),
            until_ms: 90,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        }
    }

    fn rests(pace: &TurnTiming) -> Vec<(u64, Option<u64>, bool)> {
        let all = pace.turn.iter().flat_map(|turn| &turn.rests);
        all.map(|rest| (rest.from_ms, rest.to_ms, rest.for_you))
            .collect()
    }

    #[test]
    fn it_rests_while_a_question_holds_it_up_and_while_its_paused() {
        let begins = [(1, EventKind::TurnStarted), (5, asked(true))];
        let held = begins.clone();
        assert_eq!(rests(&after(held)), [(5, None, true)]);
        let goes_on = begins.into_iter().chain([
            (9, answered()),
            (20, paused()),
            (25, paused()),
            (40, EventKind::TurnStarted),
        ]);
        let pace = after(goes_on);
        assert_eq!(rests(&pace), [(5, Some(9), true), (20, Some(40), false)]);
        assert_eq!(pace.turn.unwrap().began_ms, 1);
    }

    #[test]
    fn a_question_it_doesnt_wait_for_is_no_rest() {
        let pace = after([(1, EventKind::TurnStarted), (5, asked(false))]);
        assert_eq!(rests(&pace), []);
    }

    #[test]
    fn an_answer_doesnt_end_a_limit() {
        let begins = [(1, EventKind::TurnStarted), (5, paused()), (9, answered())];
        assert_eq!(rests(&after(begins)), [(5, None, false)]);
    }

    #[test]
    fn only_what_you_say_between_turns_begins_one_for_you() {
        let end = || EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        let you = Some(DeviceId::made_at(1));
        let by_itself = |between: Vec<EventKind>| {
            let first = [EventKind::TurnStarted, end()].into_iter();
            let all = first.chain(between).chain([EventKind::TurnStarted]);
            after((1..).zip(all)).turn.unwrap().by_itself
        };
        assert!(by_itself(vec![]));
        assert!(by_itself(vec![wrote(None)]));
        assert!(!by_itself(vec![wrote(you)]));
        assert!(!by_itself(vec![answered()]));
        assert!(by_itself(vec![answered_by_a_thread()]));
        assert!(by_itself(vec![wrote(you), EventKind::TurnStarted, end()]));
    }

    #[test]
    fn nothing_is_left_of_a_turn_thats_over() {
        let end = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        let pace = after([(1, EventKind::TurnStarted), (5, asked(true)), (9, end)]);
        assert!(pace.is_plain());
    }
}
