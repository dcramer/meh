use crate::{
    content::Block,
    event::{CheckedOut, Event, EventKind, FileChange, Step, StepStatus},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Skipped {
    pub last: u64,
    #[serde(default)]
    pub steps: u32,
    #[serde(default)]
    pub failed: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileChange>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub first: u64,
    pub last: u64,
    pub events: Vec<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_out: Option<Vec<CheckedOut>>,
}

#[must_use]
pub fn outline(events: Vec<Event>) -> Vec<Event> {
    let events: Vec<_> = events.into_iter().map(Event::brief).collect();
    let answers = visible_words(&events);
    let shown = shown_steps(&events);
    let ends = last_of_each_step(&events);
    let mut counted = HashSet::new();
    let mut outline: Vec<Event> = vec![];
    for event in events {
        let mut skipped = Skipped {
            last: event.seq,
            ..Skipped::default()
        };
        match &event.kind {
            EventKind::AgentMessage { .. } if !answers.contains(&event.seq) => {}
            EventKind::Responded(_) | EventKind::CheckedOut(_)
                if ends_with_what_was_skipped(&outline) => {}
            EventKind::Step(step) if shows_something(step) => {
                outline.push(event);
                continue;
            }
            EventKind::Step(step) if shown.contains(&step.id) => {}
            EventKind::Step(step) => {
                skipped.steps = counted.insert(step.id.clone()).into();
                if ends[&step.id] == event.seq {
                    skipped.failed = went_wrong(step).into();
                    skipped.files.clone_from(&step.files);
                }
            }
            _ => {
                outline.push(event);
                continue;
            }
        }
        match outline.last_mut().map(|last| &mut last.kind) {
            Some(EventKind::Skipped(before)) => before.join(skipped),
            _ => outline.push(Event {
                kind: EventKind::Skipped(skipped),
                ..event
            }),
        }
    }
    outline
}

fn ends_with_what_was_skipped(outline: &[Event]) -> bool {
    let last = outline.last().map(|event| &event.kind);
    matches!(last, Some(EventKind::Skipped(_)))
}

impl Skipped {
    fn join(&mut self, next: Self) {
        self.last = next.last;
        self.steps += next.steps;
        self.failed += next.failed;
        for file in next.files {
            match self.files.iter_mut().find(|known| known.path == file.path) {
                Some(known) => {
                    known.added = known.added.saturating_add(file.added);
                    known.removed = known.removed.saturating_add(file.removed);
                }
                None => self.files.push(file),
            }
        }
    }
}

fn visible_words(events: &[Event]) -> HashSet<u64> {
    let mut found = HashSet::new();
    let mut queued_from_you = HashSet::new();
    let mut begun = false;
    let mut working = false;
    let mut steered = false;
    let mut start = 0;
    for (at, event) in events.iter().enumerate() {
        let steer = match &event.kind {
            EventKind::TurnFinished {
                nothing_for_you: true,
                ..
            } => return HashSet::new(),
            EventKind::TurnStarted => {
                begun = true;
                continue;
            }
            EventKind::UserMessage {
                id,
                device: Some(_),
                queued,
                ..
            } => {
                if *queued {
                    queued_from_you.insert(*id);
                    continue;
                }
                true
            }
            EventKind::Delivered { messages, answers } => {
                let yours = messages.iter().any(|id| queued_from_you.contains(id));
                if !yours && answers.is_empty() {
                    continue;
                }
                yours
            }
            EventKind::Answered { queued: false, .. } | EventKind::Asked { .. } => false,
            kind => {
                working |= begun && is_work(kind);
                continue;
            }
        };
        let stretch = &events[start..at];
        keep_words(stretch, steered, false, &mut found);
        start = at + 1;
        if matches!(event.kind, EventKind::Asked { .. }) {
            working |= begun;
            steered = false;
        } else {
            let together = !stretch.iter().any(|event| is_work(&event.kind));
            steered = working && (steer || (together && steered));
        }
    }
    keep_words(&events[start..], steered, true, &mut found);
    found
}

fn is_work(kind: &EventKind) -> bool {
    match kind {
        EventKind::PrChanged { note, .. } | EventKind::WaitOver { note, .. } => !note.is_empty(),
        EventKind::AgentMessage { .. }
        | EventKind::Replied { .. }
        | EventKind::Step(_)
        | EventKind::Plan { .. }
        | EventKind::Compacted
        | EventKind::Shown { .. }
        | EventKind::ScreenUsed { .. }
        | EventKind::Note {
            waits_for_you: false,
            ..
        }
        | EventKind::Suggested(_)
        | EventKind::SubthreadStarted { .. }
        | EventKind::SubthreadFinished { .. }
        | EventKind::ThreadRead { .. }
        | EventKind::ThreadTold { .. }
        | EventKind::ThreadStopped { .. }
        | EventKind::ThreadSplitOff { .. }
        | EventKind::ModelChanged { .. }
        | EventKind::Paused { .. }
        | EventKind::SignInNeeded { .. }
        | EventKind::Skipped(_) => true,
        _ => false,
    }
}

fn keep_words(events: &[Event], steered: bool, last: bool, found: &mut HashSet<u64>) {
    if events
        .iter()
        .any(|event| matches!(event.kind, EventKind::Replied { .. }))
    {
        return;
    }
    let said = |event: &&Event| matches!(event.kind, EventKind::AgentMessage { .. });
    if steered && let Some(first) = events.iter().find(said) {
        found.insert(first.seq);
    }
    if (!steered || last)
        && let Some(latest) = events.iter().rfind(said)
    {
        found.insert(latest.seq);
    }
}

fn steps(events: &[Event]) -> impl Iterator<Item = (u64, &Step)> {
    events.iter().filter_map(|event| match &event.kind {
        EventKind::Step(step) => Some((event.seq, step)),
        _ => None,
    })
}

fn shows_something(step: &Step) -> bool {
    let is_plain = |block: &Block| matches!(block, Block::Text { .. } | Block::Structured { .. });
    !step.result.iter().all(is_plain)
}

fn shown_steps(events: &[Event]) -> HashSet<String> {
    let shown = steps(events).filter(|(_, step)| shows_something(step));
    shown.map(|(_, step)| step.id.clone()).collect()
}

fn last_of_each_step(events: &[Event]) -> HashMap<String, u64> {
    steps(events)
        .map(|(seq, step)| (step.id.clone(), seq))
        .collect()
}

fn went_wrong(step: &Step) -> bool {
    let has_exit_code = step.brief.is_some_and(|brief| brief.exit_code.is_some());
    step.status == StepStatus::Failed && !has_exit_code
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::Data,
        event::{Response, StepKind, TurnEnd, Usage},
        id::{DeviceId, MessageId, QuestionId},
    };

    fn log(kinds: Vec<EventKind>) -> Vec<Event> {
        let event = |(seq, kind)| Event {
            seq,
            at_ms: seq * 10,
            kind,
        };
        (1..).zip(kinds).map(event).collect()
    }

    fn says(id: u64, text: &str) -> EventKind {
        EventKind::AgentMessage {
            id: MessageId::made_at(id),
            content: vec![Block::text(text)],
        }
    }

    fn message(id: MessageId, queued: bool, from_you: bool) -> EventKind {
        EventKind::UserMessage {
            id,
            content: vec![Block::text("Which tests?")],
            device: from_you.then(|| DeviceId::made_at(1)),
            queued,
            from: None,
        }
    }

    fn delivered(messages: Vec<MessageId>) -> EventKind {
        EventKind::Delivered {
            messages,
            answers: vec![],
        }
    }

    fn words(kinds: Vec<EventKind>) -> Vec<u64> {
        outline(log(kinds))
            .into_iter()
            .filter(|event| matches!(event.kind, EventKind::AgentMessage { .. }))
            .map(|event| event.seq)
            .collect()
    }

    fn step(id: &str, status: StepStatus) -> Step {
        Step {
            id: id.into(),
            kind: StepKind::Run,
            subject: "make".into(),
            status,
            files: vec![],
            result: vec![],
            helper: None,
            tool: None,
            brief: None,
            about: None,
        }
    }

    fn does(id: &str) -> [EventKind; 2] {
        [StepStatus::Running, StepStatus::Done].map(|status| EventKind::Step(step(id, status)))
    }

    fn edits(id: &str, path: &str, added: u32) -> EventKind {
        let files = vec![FileChange {
            path: path.into(),
            added,
            removed: 1,
        }];
        EventKind::Step(Step {
            files,
            ..step(id, StepStatus::Done)
        })
    }

    fn over() -> EventKind {
        EventKind::turn_finished(TurnEnd::Finished, Usage::default())
    }

    fn skipped(event: &Event) -> &Skipped {
        match &event.kind {
            EventKind::Skipped(skipped) => skipped,
            other => panic!("{other:?}"),
        }
    }

    fn seqs(events: &[Event]) -> Vec<(u64, u64)> {
        let range = |event: &Event| (event.seq, event.last_seq());
        events.iter().map(range).collect()
    }

    #[test]
    fn the_work_of_a_turn_is_counted_and_its_answer_stays() {
        let [starts, ends] = does("a");
        let short = outline(log(vec![
            EventKind::TurnStarted,
            says(1, "Looking."),
            starts,
            ends,
            edits("b", "a.rs", 2),
            edits("c", "a.rs", 3),
            says(2, "Done."),
            over(),
        ]));
        assert_eq!(seqs(&short), [(1, 1), (2, 6), (7, 7), (8, 8)]);
        assert_eq!(short[1].at_ms, 20);
        let left_out = skipped(&short[1]);
        assert_eq!((left_out.steps, left_out.failed), (3, 0));
        let changed = FileChange {
            path: "a.rs".into(),
            added: 5,
            removed: 2,
        };
        assert_eq!(left_out.files, [changed]);
        assert!(matches!(short[2].kind, EventKind::AgentMessage { .. }));
    }

    #[test]
    fn what_was_measured_never_breaks_up_the_work_or_adds_to_it() {
        let checked_out = EventKind::CheckedOut(CheckedOut {
            at: 1,
            commit: "a".into(),
            branch: None,
            repository: None,
        });
        let responded = || EventKind::Responded(Response::default());
        let [starts, ends] = does("a");
        let short = outline(log(vec![
            EventKind::TurnStarted,
            starts,
            checked_out,
            ends,
            responded(),
            says(1, "Done."),
            responded(),
            over(),
        ]));
        assert_eq!(seqs(&short), [(1, 1), (2, 5), (6, 6), (7, 7), (8, 8)]);
        assert_eq!(skipped(&short[1]).steps, 1);
        assert_eq!(short[3].kind, responded());
    }

    #[test]
    fn what_it_said_before_a_question_stays_too() {
        let asked = EventKind::Asked {
            id: QuestionId::made_at(1),
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        };
        let short = outline(log(vec![
            EventKind::TurnStarted,
            says(1, "Looking."),
            says(2, "Two ways."),
            asked,
            says(3, "Meanwhile."),
            says(4, "Done."),
            over(),
        ]));
        assert_eq!(
            seqs(&short),
            [(1, 1), (2, 2), (3, 3), (4, 4), (5, 5), (6, 6), (7, 7)]
        );
        for at in [1, 4] {
            assert_eq!(
                *skipped(&short[at]),
                Skipped {
                    last: at as u64 + 1,
                    ..Skipped::default()
                }
            );
        }
    }

    #[test]
    fn answers_to_messages_during_work_survive_updates_and_a_pause() {
        let first = MessageId::made_at(1);
        let second = MessageId::made_at(2);
        let mut turn = vec![
            message(MessageId::made_at(0), false, true),
            EventKind::TurnStarted,
            says(1, "Looking."),
            message(first, true, true),
            delivered(vec![first]),
            says(2, "The login tests."),
        ];
        let updates = |from| (from..from + 12).map(|i| says(i, "Still running."));
        turn.extend(updates(10));
        turn.extend([
            EventKind::Paused {
                window: "5-hour".into(),
                until_ms: 0,
                auto_resume: true,
                tries_again: false,
                cut_off: None,
            },
            EventKind::turn_finished(TurnEnd::Interrupted, Usage::default()),
            EventKind::Resumed,
            EventKind::TurnStarted,
        ]);
        turn.extend(updates(30));
        turn.extend([
            message(second, true, true),
            delivered(vec![second]),
            EventKind::Step(step("s", StepStatus::Done)),
            says(3, "Also signup."),
        ]);
        turn.extend(updates(50));
        turn.extend([says(4, "All passed."), over()]);
        assert_eq!(words(turn), [3, 6, 38, 51]);
    }

    #[test]
    fn queued_messages_split_the_work_only_when_taken() {
        let first = MessageId::made_at(1);
        let second = MessageId::made_at(2);
        let turn = vec![
            EventKind::TurnStarted,
            says(1, "Starting."),
            message(first, true, true),
            says(2, "Looking."),
            message(second, true, false),
            delivered(vec![first, second]),
            says(3, "The login tests."),
            says(4, "Running."),
            says(5, "All passed."),
            over(),
        ];
        assert_eq!(words(turn), [4, 7, 9]);
    }

    #[test]
    fn a_lead_or_a_message_from_a_thread_keeps_only_the_latest_words() {
        let id = MessageId::made_at(1);
        for before in [
            vec![message(id, true, true), delivered(vec![id])],
            vec![EventKind::Compacted, message(id, false, false)],
            vec![says(3, "Looking."), message(id, false, false)],
            vec![
                EventKind::Compacted,
                message(id, true, false),
                delivered(vec![id]),
            ],
        ] {
            let mut turn = vec![EventKind::TurnStarted];
            turn.extend(before);
            turn.extend([says(1, "Looking."), says(2, "Done."), over()]);
            let last = turn.len() as u64 - 1;
            assert_eq!(words(turn), [last]);
        }
    }

    #[test]
    fn a_reply_supersedes_only_the_words_in_its_own_stretch() {
        let turn = vec![
            EventKind::TurnStarted,
            says(1, "Looking."),
            message(MessageId::made_at(1), false, true),
            says(2, "Checking."),
            EventKind::Replied {
                id: MessageId::made_at(2),
                content: vec![Block::text("Login.")],
            },
            says(3, "Replied."),
            message(MessageId::made_at(3), false, true),
            says(4, "Also signup."),
            over(),
        ];
        assert_eq!(words(turn), [2, 8]);
    }

    #[test]
    fn a_quiet_turn_keeps_no_agent_messages() {
        let quiet = EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default().into(),
            nothing_for_you: true,
        };
        let turn = vec![
            EventKind::TurnStarted,
            says(1, "Checking."),
            says(2, "Nothing for you."),
            quiet,
        ];
        assert!(words(turn).is_empty());
    }

    #[test]
    fn a_step_that_shows_a_picture_stays_and_isnt_counted_twice() {
        let [starts, _] = does("a");
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            size: None,
        };
        let ends = EventKind::Step(Step {
            result: vec![Block::text("printed"), picture.clone()],
            ..step("a", StepStatus::Done)
        });
        let short = outline(log(vec![EventKind::TurnStarted, starts, ends, over()]));
        assert_eq!(seqs(&short), [(1, 1), (2, 2), (3, 3), (4, 4)]);
        assert_eq!(skipped(&short[1]).steps, 0);
        let EventKind::Step(step) = &short[2].kind else {
            panic!("{short:?}");
        };
        assert_eq!(step.result, [Block::text(""), picture]);
    }

    #[test]
    fn a_step_counts_once_even_when_something_happens_during_it() {
        let failed = || EventKind::Step(step("a", StepStatus::Failed));
        let exits = EventKind::Step(Step {
            result: vec![Block::text("Exit code 1\nno")],
            ..step("b", StepStatus::Failed)
        });
        let [starts, _] = does("a");
        let short = outline(log(vec![
            starts,
            EventKind::Compacted,
            failed(),
            exits,
            over(),
        ]));
        assert_eq!(seqs(&short), [(1, 1), (2, 2), (3, 4), (5, 5)]);
        let counts = [0, 2].map(|at| (skipped(&short[at]).steps, skipped(&short[at]).failed));
        assert_eq!(counts, [(1, 0), (1, 1)]);
    }
}
