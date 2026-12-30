use super::*;
use crate::{
    content::Block,
    event::{BackgroundTask, Usage},
    id::ThreadId,
};
use StepStatus::{Done, Failed, Running};

#[derive(Default)]
struct Log(ActivityLog);

impl Log {
    fn at(&mut self, minute: u64, kind: EventKind) -> &mut Self {
        let (seq, at_ms) = (self.0.seq + 1, minute * 60_000);
        self.0.saw(&Event { seq, at_ms, kind });
        self
    }

    fn parts(&self) -> Vec<Vec<(&str, usize)>> {
        let asks = self.0.asks.iter();
        let parts = asks.map(|ask| ask.parts.iter());
        parts
            .map(|parts| {
                parts
                    .map(|part| (part.what.as_str(), part.steps.len()))
                    .collect()
            })
            .collect()
    }

    fn asked(&self) -> Vec<&str> {
        self.0.asks.iter().map(|ask| ask.text.as_str()).collect()
    }
}

fn asks(id: u64, text: &str, queued: bool) -> EventKind {
    EventKind::UserMessage {
        id: MessageId::made_at(id),
        content: vec![Block::text(text)],
        device: None,
        queued,
        from: None,
        artifact: None,
        reply_to: None,
    }
}

fn step(id: &str, of: Option<&str>, status: StepStatus) -> EventKind {
    EventKind::Step(a_step(id, of, status))
}

fn a_step(id: &str, of: Option<&str>, status: StepStatus) -> Step {
    Step {
        id: id.into(),
        kind: StepKind::Run,
        subject: format!("do {id}\nand more"),
        status,
        files: vec![],
        result: vec![],
        helper: of.map(str::to_owned),
        tool: None,
        brief: None,
        about: None,
        mcp: None,
    }
}

fn says(text: &str) -> EventKind {
    EventKind::AgentMessage {
        id: MessageId::made_at(1),
        content: vec![Block::text(text)],
    }
}

fn plans(steps: &[(&str, PlanStatus)]) -> EventKind {
    let item = |(text, status): &(&str, PlanStatus)| PlanItem {
        text: (*text).into(),
        status: *status,
    };
    EventKind::Plan {
        items: steps.iter().map(item).collect(),
    }
}

fn over() -> EventKind {
    EventKind::turn_finished(TurnEnd::Finished, Usage::default())
}

#[test]
fn each_thing_somebody_asked_has_what_came_of_it() {
    let mut log = Log::default();
    let queued = asks(2, "And the docs", true);
    let EventKind::UserMessage { id, .. } = queued else {
        unreachable!()
    };
    log.at(1, asks(1, "Fix **it**\n\nplease", false))
        .at(1, EventKind::TurnStarted)
        .at(2, step("a", None, Running))
        .at(3, queued)
        .at(4, step("a", None, Done))
        .at(5, over());
    assert_eq!(log.asked(), ["Fix it please"]);
    let delivered = EventKind::Delivered {
        messages: vec![id],
        answers: vec![],
    };
    log.at(9, EventKind::TurnStarted)
        .at(9, delivered)
        .at(9, step("b", None, Running));
    assert_eq!(log.asked(), ["Fix it please", "And the docs"]);
    let when = log.0.asks.iter().map(|ask| (ask.from_ms, ask.to_ms));
    let when: Vec<_> = when.collect();
    assert_eq!(when, [(60_000, Some(5 * 60_000)), (9 * 60_000, None)]);
}

#[test]
fn what_a_turn_did_before_it_said_which_message_it_heard_is_that_messages() {
    let thread = ThreadId::made_at(7);
    let subthread = EventKind::SubthreadStarted {
        thread,
        title: "Docs".into(),
        files: vec![],
    };
    let heard = |message: &EventKind| match message {
        EventKind::UserMessage { id, .. } => EventKind::Delivered {
            messages: vec![*id],
            answers: vec![],
        },
        _ => unreachable!(),
    };
    let docs = asks(2, "And the docs", true);
    let quickly = asks(3, "Quickly", true);
    let (heard_docs, heard_quickly) = (heard(&docs), heard(&quickly));
    let mut log = Log::default();
    log.at(1, asks(1, "Fix it", false))
        .at(1, EventKind::TurnStarted)
        .at(2, step("a", None, Done))
        .at(3, docs)
        .at(4, over())
        .at(6, EventKind::TurnStarted)
        .at(6, subthread)
        .at(7, step("b", None, Done))
        .at(8, heard_docs)
        .at(9, quickly)
        .at(9, step("c", None, Done))
        .at(10, heard_quickly)
        .at(10, step("d", None, Running));
    assert_eq!(log.asked(), ["Fix it", "And the docs", "Quickly"]);
    let steps = log.0.asks.iter().map(|ask| {
        let steps = ask.parts.iter().flat_map(|part| &part.steps);
        steps.map(|did| did.id.as_str()).collect::<Vec<_>>()
    });
    let steps: Vec<_> = steps.collect();
    assert_eq!(steps, [vec!["a"], vec!["b", "c"], vec!["d"]]);
    let when = log.0.asks.iter().map(|ask| (ask.from_ms, ask.to_ms));
    let minutes = |from: u64, to: Option<u64>| (from * 60_000, to.map(|to| to * 60_000));
    assert_eq!(
        when.collect::<Vec<_>>(),
        [minutes(1, Some(4)), minutes(6, Some(10)), minutes(10, None)]
    );
}

#[test]
fn a_message_an_agent_hears_again_after_it_died_is_asked_for_once() {
    let quickly = asks(2, "Quickly", true);
    let EventKind::UserMessage { id, .. } = quickly else {
        unreachable!()
    };
    let heard = || EventKind::Delivered {
        messages: vec![id],
        answers: vec![],
    };
    let mut log = Log::default();
    log.at(1, asks(1, "Fix it", false))
        .at(1, EventKind::TurnStarted)
        .at(2, quickly)
        .at(3, heard())
        .at(3, step("a", None, Done))
        .at(4, over())
        .at(5, EventKind::TurnStarted)
        .at(5, heard())
        .at(6, step("b", None, Done));
    assert_eq!(log.asked(), ["Fix it", "Quickly"]);
}

#[test]
fn a_turn_nobody_asked_for_carries_on_with_the_last_thing() {
    let mut log = Log::default();
    log.at(1, asks(1, "Fix it", false))
        .at(1, EventKind::TurnStarted)
        .at(2, step("a", None, Done))
        .at(3, over())
        .at(8, EventKind::TurnStarted)
        .at(8, step("b", None, Running));
    assert_eq!(log.asked(), ["Fix it"]);
    assert_eq!(log.0.asks[0].to_ms, None);
    assert_eq!(log.0.asks[0].parts.len(), 2);
}

#[test]
fn a_plan_names_what_the_steps_are_for_and_going_back_to_one_adds_to_it() {
    use PlanStatus::{Doing, Done as StepEntry, Pending};
    let mut log = Log::default();
    log.at(1, asks(1, "Fix it", false))
        .at(1, EventKind::TurnStarted)
        .at(1, says("Let me look first. Then I'll plan."))
        .at(1, step("look", None, Done))
        .at(2, plans(&[("Find it", Doing), ("Fix it", Pending)]))
        .at(2, step("a", None, Done))
        .at(3, says("Found it."))
        .at(3, step("b", None, Done))
        .at(4, plans(&[("Find it", StepEntry), ("Fix it", Doing)]))
        .at(4, step("c", None, Done))
        .at(5, plans(&[("Find it", Doing), ("Fix it", Pending)]))
        .at(5, step("d", None, Running));
    let parts = [("Let me look first.", 1), ("Find it", 3), ("Fix it", 1)];
    assert_eq!(log.parts(), [parts]);
    let ends: Vec<_> = log.0.asks[0].parts.iter().map(|it| it.to_ms).collect();
    assert_eq!(ends, [Some(2 * 60_000), None, Some(5 * 60_000)]);
    assert_eq!(log.0.plan.len(), 2);
}

#[test]
fn without_a_plan_what_it_says_starts_the_next_part() {
    let mut log = Log::default();
    log.at(1, asks(1, "Fix it", false))
        .at(1, EventKind::TurnStarted)
        .at(1, step("a", None, Done))
        .at(1, step("b", None, Done))
        .at(2, says("Now the tests."))
        .at(2, step("c", None, Done));
    assert_eq!(log.parts(), [[("", 2), ("Now the tests.", 1)]]);
}

#[test]
fn a_step_says_how_it_went_in_one_line() {
    let ran = |text: &str, status| {
        let result = vec![Block::text(text)];
        let step = Step {
            result,
            ..a_step("a", None, status)
        };
        excerpt::result(&step)
    };
    let tests = "running 41 tests\ntest result: ok. 41 passed; 0 failed; 0 ignored";
    assert_eq!(ran(tests, Done).as_deref(), Some("41 passed"));
    assert_eq!(ran("one\n  two  \n\n---\n", Done).as_deref(), Some("two"));
    assert_eq!(ran("", Done), None);
}

#[test]
fn files_it_changed_are_told_once() {
    let edits = |id: &str, path: &str, added| {
        let files = vec![FileChange {
            path: path.into(),
            added,
            removed: 1,
        }];
        let kind = StepKind::Edit;
        EventKind::Step(Step {
            files,
            kind,
            ..a_step(id, None, Done)
        })
    };
    let mut log = Log::default();
    log.at(1, edits("a", "a.rs", 2))
        .at(1, edits("b", "b.rs", 1))
        .at(1, edits("c", "a.rs", 3));
    let files = log.0.asks[0].parts[0].files.iter();
    let files = files.map(|it| (it.path.as_str(), it.added, it.removed));
    let files: Vec<_> = files.collect();
    assert_eq!(files, [("b.rs", 1, 1), ("a.rs", 5, 2)]);
}

#[test]
fn a_step_that_others_name_is_a_helper_and_tells_what_it_found() {
    let mut log = Log::default();
    log.at(1, EventKind::TurnStarted)
        .at(1, step("a", None, Running))
        .at(1, step("b", None, Running))
        .at(2, step("a1", Some("a"), Running))
        .at(3, step("a1", Some("a"), Done))
        .at(3, step("a2", Some("a"), Running))
        .at(4, step("deep", Some("a2"), Running));
    assert_eq!(log.parts(), [[("", 1)]]);
    let whats = |log: &Log| -> Vec<_> {
        let helpers = log.0.asks[0].parts[0].helpers.iter();
        helpers.map(|it| (it.what.clone(), it.is_going())).collect()
    };
    let is = |what: &str, going| (what.to_owned(), going);
    assert_eq!(whats(&log), [is("do a", true), is("do a2", true)]);
    let found = Step {
        result: vec![Block::text("11 calls. They're in 4 places.")],
        ..a_step("a", None, Done)
    };
    log.at(5, step("deep", Some("a2"), Done))
        .at(5, step("a2", Some("a"), Failed))
        .at(6, EventKind::Step(found));
    assert_eq!(whats(&log), [is("do a", false), is("do a2", false)]);
    let helpers = &log.0.asks[0].parts[0].helpers;
    assert_eq!(helpers[0].found.as_deref(), Some("11 calls."));
    assert!(helpers[1].failed);
}

#[test]
fn a_helper_goes_on_after_the_turn_only_while_something_runs_behind_it() {
    let tasks = |ids: &[&str]| {
        let task = |id: &&str| BackgroundTask {
            id: format!("task of {id}"),
            subject: String::new(),
            since_ms: None,
            is_left: false,
            helper: Some((*id).into()),
        };
        EventKind::Background {
            tasks: ids.iter().map(task).collect(),
        }
    };
    let is_going = |log: &Log| log.0.asks[0].parts[0].helpers[0].is_going();
    let mut log = Log::default();
    log.at(1, EventKind::TurnStarted)
        .at(1, step("a", None, Running))
        .at(2, step("a1", Some("a"), Running))
        .at(2, tasks(&["a"]))
        .at(3, over());
    assert!(is_going(&log));
    log.at(6, tasks(&[]));
    assert!(!is_going(&log));
    let worked = |to| Span {
        is: ActivityKind::Working,
        from_ms: 60_000,
        to_ms: Some(to),
    };
    assert_eq!(log.0.spans, [worked(6 * 60_000)]);
}

#[test]
fn starting_a_subthread_is_a_part_and_it_knows_when_it_waited_for_you() {
    let (thread, question) = (ThreadId::made_at(1), QuestionId::made_at(1));
    let mut log = Log::default();
    log.at(1, EventKind::TurnStarted)
        .at(1, says("I'll split it up."))
        .at(
            2,
            EventKind::SubthreadStarted {
                thread,
                title: "Half".into(),
                files: vec![],
            },
        )
        .at(
            5,
            EventKind::Asked {
                id: question,
                question: "Which?".into(),
                choices: vec![],
                pick: None,
                blocks: true,
                offer: None,
            },
        )
        .at(6, over());
    assert_eq!(log.parts(), [[("I'll split it up.", 0)]]);
    let spans: Vec<_> = log.0.spans.iter().map(|it| (it.is, it.to_ms)).collect();
    let minute = 60_000;
    assert_eq!(
        spans,
        [
            (ActivityKind::Working, Some(5 * minute)),
            (ActivityKind::Asking, None)
        ]
    );
}

#[test]
fn it_keeps_every_part_of_a_long_thread_and_stays_small_in_one_without_end() {
    let mut log = Log::default();
    for ask in 0..210 {
        if ask == 6 {
            assert_eq!(
                log.0.asks.iter().map(|ask| ask.parts.len()).sum::<usize>(),
                360
            );
            assert_eq!(log.0.earlier, 0);
        }
        log.at(1, asks(ask, &"long words ".repeat(100), false));
        for at in 0..60 {
            log.at(1, says(&"and longer ones ".repeat(40)));
            let id = format!("{ask}-{at}");
            log.at(1, step(&id, None, Running))
                .at(1, step(&id, None, Done));
        }
    }
    let trail = &log.0;
    assert_eq!(trail.asks.len(), ASKS);
    let parts: usize = trail.asks.iter().map(|ask| ask.parts.len()).sum();
    assert_eq!(parts, PARTS_AND_HELPERS);
    assert_eq!(trail.earlier as usize, 210 * 60 - PARTS_AND_HELPERS);
    let steps: usize = trail.asks.iter().flat_map(|ask| &ask.parts).map(kept).sum();
    assert!(steps <= STEPS_IN_ALL);
    let bytes = serde_json::to_string(trail).unwrap().len();
    assert!(bytes < 250_000, "{bytes}");
}

#[test]
fn it_goes_over_the_wire_as_it_was() {
    let mut log = Log::default();
    log.at(1, asks(1, "Fix it", false))
        .at(1, step("a", None, Done));
    let json = serde_json::to_string(&log.0).unwrap();
    let mut read: ActivityLog = serde_json::from_str(&json).unwrap();
    read.now = log.0.now.clone();
    assert_eq!(read, log.0);
    assert_eq!(
        serde_json::from_str::<ActivityLog>("{}").unwrap(),
        ActivityLog::default()
    );
}
