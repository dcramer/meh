use crate::{
    compat_serde::lenient_de,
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
    #[serde(deserialize_with = "lenient_de::events")]
    pub events: Vec<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_out: Option<Vec<CheckedOut>>,
}

#[must_use]
pub fn outline(events: Vec<Event>) -> Vec<Event> {
    let events: Vec<_> = events.into_iter().map(Event::brief).collect();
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
            kind if kind.is_a_measurement() && ends_with_what_was_skipped(&outline) => {}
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

fn steps(events: &[Event]) -> impl Iterator<Item = (u64, &Step)> {
    events.iter().filter_map(|event| match &event.kind {
        EventKind::Step(step) => Some((event.seq, step)),
        _ => None,
    })
}

fn shows_something(step: &Step) -> bool {
    step.result.iter().any(|block| match block {
        Block::Image { .. } | Block::Audio { .. } | Block::Resource { .. } | Block::App { .. } => {
            true
        }
        Block::Text { .. } | Block::ResourceLink { .. } | Block::Structured { .. } => false,
    })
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
    use crate::content::Looks;
    use crate::{
        content::Data,
        event::{Response, StepKind, TurnEnd, Usage},
        id::MessageId,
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
            mcp: None,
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
    fn the_work_of_a_turn_is_counted_between_all_it_said() {
        let [starts, ends] = does("a");
        let short = outline(log(vec![
            EventKind::TurnStarted,
            says(1, "Looking."),
            starts,
            ends,
            edits("b", "a.rs", 2),
            edits("c", "a.rs", 3),
            says(2, "Nearly."),
            edits("d", "b.rs", 1),
            says(3, "Done."),
            over(),
        ]));
        assert_eq!(
            seqs(&short),
            [(1, 1), (2, 2), (3, 6), (7, 7), (8, 8), (9, 9), (10, 10)]
        );
        assert_eq!(short[2].at_ms, 30);
        let left_out = skipped(&short[2]);
        assert_eq!((left_out.steps, left_out.failed), (3, 0));
        let changed = FileChange {
            path: "a.rs".into(),
            added: 5,
            removed: 2,
        };
        assert_eq!(left_out.files, [changed]);
        assert_eq!(skipped(&short[4]).steps, 1);
        for at in [1, 3, 5] {
            assert!(matches!(short[at].kind, EventKind::AgentMessage { .. }));
        }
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
    fn a_step_that_shows_a_picture_stays_and_isnt_counted_twice() {
        let [starts, _] = does("a");
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            looks: Looks::default(),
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

    #[test]
    fn a_step_with_only_a_resource_link_is_folded_into_skipped() {
        let link = Block::ResourceLink {
            uri: "file:///home/you/.meh/accounts/antigravity/output.txt".into(),
            name: "mcp_tool_output".into(),
            mime: Some("text/plain".into()),
            bytes: Some(4096),
            resource: None,
        };
        let [starts, _] = does("a");
        let ends = EventKind::Step(Step {
            result: vec![link.clone()],
            ..step("a", StepStatus::Done)
        });
        let failed = EventKind::Step(Step {
            result: vec![link.clone()],
            ..step("b", StepStatus::Failed)
        });
        let short = outline(log(vec![
            EventKind::TurnStarted,
            starts,
            ends,
            failed,
            says(1, "Done."),
            over(),
        ]));
        assert_eq!(seqs(&short), [(1, 1), (2, 4), (5, 5), (6, 6)]);
        let left_out = skipped(&short[1]);
        assert_eq!((left_out.steps, left_out.failed), (2, 1));

        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            looks: Looks::default(),
        };
        let mixed = EventKind::Step(Step {
            result: vec![link.clone(), picture.clone()],
            ..step("c", StepStatus::Done)
        });
        let kept = outline(log(vec![EventKind::TurnStarted, mixed, over()]));
        assert_eq!(seqs(&kept), [(1, 1), (2, 2), (3, 3)]);
        let EventKind::Step(kept_step) = &kept[1].kind else {
            panic!("{kept:?}");
        };
        assert_eq!(kept_step.result, [link, picture]);
    }
}
