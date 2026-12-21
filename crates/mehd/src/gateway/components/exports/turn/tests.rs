use super::*;
use meh_link::api::usage::Ended;
use meh_proto::{
    event::{ModelChoice, StepKind, SubthreadEnd},
    id::{ProfileId, ProjectId},
    tally::Tally,
};
use std::sync::LazyLock;

static THREAD: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(1));
static SHOP: LazyLock<ProjectId> = LazyLock::new(|| ProjectId::made_at(1));

pub(in super::super) fn used(end: Ended, by_model: &[(&str, Usage)]) -> TurnUsed {
    let by_model: BTreeMap<_, _> = by_model
        .iter()
        .map(|(model, usage)| ((*model).to_owned(), *usage))
        .collect();
    TurnUsed {
        number: 1,
        thread: *THREAD,
        parent: None,
        seq: 0,
        project: *SHOP,
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "big".into(),
            effort: Some("high".into()),
        },
        began_ms: 1000,
        ended_ms: 9000,
        end,
        usage: Tally {
            all: by_model.values().copied().sum(),
            by_model,
        },
        by_itself: false,
        rests: vec![],
    }
}

fn usage(input: u64, output: u64) -> Usage {
    Usage {
        input,
        output,
        cache_read: 100,
        cache_write: 10,
        cost_micros: None,
    }
}

fn traced(end: Ended, by_model: &[(&str, Usage)], kinds: Vec<(u64, EventKind)>) -> Vec<Span> {
    let about = About {
        used: used(end, by_model),
        agent: "Claude Code",
        provider: "anthropic",
        project: Some("shop".into()),
        title: "Fix it".into(),
    };
    let mut turn = Turn::new(about, 1);
    for (seq, (at_ms, kind)) in (1..).zip(kinds) {
        turn.saw(&Event { seq, at_ms, kind });
    }
    turn.ends()
}

fn told(text: &str, queued: bool) -> (MessageId, EventKind) {
    let id = MessageId::made_at(1);
    let content = vec![Block::text(text)];
    let kind = EventKind::UserMessage {
        id,
        content,
        device: None,
        queued,
        from: None,
    };
    (id, kind)
}

fn says(text: &str) -> EventKind {
    EventKind::AgentMessage {
        id: MessageId::made_at(1),
        content: vec![Block::text(text)],
    }
}

fn step(id: &str, status: StepStatus, helper: Option<&str>) -> EventKind {
    EventKind::Step(Step {
        id: id.into(),
        kind: StepKind::Run,
        subject: format!("run {id}"),
        status,
        files: vec![],
        result: match status {
            StepStatus::Running => vec![],
            _ => vec![Block::text(format!("{id} printed"))],
        },
        helper: helper.map(Into::into),
        tool: Some("Bash".into()),
        brief: None,
        about: None,
    })
}

fn finished() -> EventKind {
    EventKind::turn_finished(TurnEnd::Finished, Usage::default())
}

fn says_of<'a>(span: &'a Span, name: &str) -> Option<&'a Said> {
    let mut about = span.about.iter();
    about.find(|(its, _)| *its == name).map(|(_, said)| said)
}

fn json_of(span: &Span, name: &str) -> Value {
    match says_of(span, name) {
        Some(Said::Whole(value)) => value.clone(),
        other => panic!("{name} is {other:?} in {span:?}"),
    }
}

fn named<'a>(spans: &'a [Span], name: &str) -> Vec<&'a Span> {
    let mut found: Vec<_> = spans.iter().filter(|span| span.name == name).collect();
    found.sort_by_key(|span| span.start_ms);
    found
}

fn times(span: &Span) -> (u64, u64) {
    (span.start_ms, span.end_ms)
}

const RUNNING: StepStatus = StepStatus::Running;
const DONE: StepStatus = StepStatus::Done;

#[test]
fn a_turn_is_a_trace_of_what_the_agent_was_asked_said_and_ran() {
    let (_, asks) = told("Fix it", false);
    let spans = traced(
        Ended::Finished,
        &[("big", usage(5, 7)), ("small", usage(1, 2))],
        vec![
            (990, asks),
            (1000, EventKind::TurnStarted),
            (2000, says("I'll look")),
            (2100, step("a", RUNNING, None)),
            (2200, step("b", RUNNING, None)),
            (3000, step("a", DONE, None)),
            (4000, step("b", StepStatus::Failed, None)),
            (8000, says("Fixed")),
            (9000, finished()),
        ],
    );
    let [root] = named(&spans, "invoke_agent Claude Code")[..] else {
        panic!("{spans:#?}")
    };
    assert_eq!((root.parent, times(root)), (None, (1000, 9000)));
    assert_eq!(root.failed, None);
    let text = |role: &str, text: &str| json!([{"role": role, "parts": [{"type": "text", "content": text}]}]);
    assert_eq!(
        json_of(root, "gen_ai.input.messages"),
        text("user", "Fix it")
    );
    let said = json_of(root, "gen_ai.output.messages");
    assert_eq!(said[0]["parts"][0]["content"], "Fixed");
    assert_eq!(said[0]["finish_reason"], "stop");
    assert_eq!(
        says_of(root, "gen_ai.usage.input_tokens"),
        Some(&Said::Count(226)),
        "the input has what was cached too"
    );

    let chats = named(&spans, "chat big");
    let all: Vec<_> = chats.iter().map(|chat| times(chat)).collect();
    assert_eq!(all, [(1000, 2100), (4000, 9000)]);
    assert!(chats.iter().all(|chat| chat.parent == Some(root.id)));
    let first = json_of(chats[0], "gen_ai.output.messages");
    let parts = first[0]["parts"].as_array().unwrap();
    let kinds: Vec<_> = parts.iter().map(|part| &part["type"]).collect();
    assert_eq!(kinds, ["text", "tool_call", "tool_call"]);
    assert_eq!(parts[1]["arguments"], json!({"command": "run a"}));
    assert_eq!(first[0]["finish_reason"], "tool_call");
    assert_eq!(says_of(chats[0], "gen_ai.usage.output_tokens"), None);
    assert_eq!(
        says_of(chats[1], "gen_ai.usage.output_tokens"),
        Some(&Said::Count(7))
    );
    let [small] = named(&spans, "chat small")[..] else {
        panic!("{spans:#?}")
    };
    assert_eq!(says_of(small, CACHE_WRITTEN), Some(&Said::Count(10)));

    let tools = named(&spans, "execute_tool Bash");
    let all: Vec<_> = tools.iter().map(|tool| times(tool)).collect();
    assert_eq!(all, [(2100, 3000), (2200, 4000)]);
    let result = json_of(tools[0], "gen_ai.tool.call.result");
    assert_eq!(result, json!({"value": "a printed"}));
    assert_eq!(tools[0].failed, None);
    assert_eq!(tools[1].failed.as_ref().unwrap().is, "tool_failed");
    let ids: std::collections::BTreeSet<_> = spans.iter().map(|span| span.id).collect();
    assert_eq!(ids.len(), spans.len());
}

#[test]
fn a_helper_is_an_agent_below_the_tool_that_started_it() {
    let spans = traced(
        Ended::Finished,
        &[],
        vec![
            (1000, EventKind::TurnStarted),
            (2000, step("ask", RUNNING, None)),
            (2500, step("in", RUNNING, Some("ask"))),
            (3000, step("in", DONE, Some("ask"))),
            (4000, step("ask", DONE, None)),
            (9000, finished()),
        ],
    );
    let tools = named(&spans, "execute_tool Bash");
    let agents = named(&spans, "invoke_agent Claude Code");
    let [root, helper] = agents[..] else {
        panic!("{agents:#?}")
    };
    assert_eq!(tools[0].parent, Some(root.id));
    assert_eq!(helper.parent, Some(tools[0].id));
    assert_eq!(tools[1].parent, Some(helper.id));
    assert_eq!(times(helper), (2500, 3000));
    assert_eq!(named(&spans, "chat big").len(), 2, "only the agent's own");
}

#[test]
fn what_waited_in_line_is_heard_when_its_delivered() {
    let (id, waits) = told("Also this", true);
    let kinds = vec![
        (1000, EventKind::TurnStarted),
        (1500, waits),
        (2000, says("First")),
        (
            3000,
            EventKind::Delivered {
                messages: vec![id],
                answers: vec![],
            },
        ),
        (4000, says("Second")),
        (9000, finished()),
    ];
    let spans = traced(Ended::Finished, &[], kinds);
    let chats = named(&spans, "chat big");
    let [first, second] = chats[..] else {
        panic!("{chats:#?}")
    };
    assert_eq!(says_of(first, "gen_ai.input.messages"), None);
    let heard = json_of(second, "gen_ai.input.messages");
    assert_eq!(heard[0]["parts"][0]["content"], "Also this");
    assert_eq!(times(second), (3000, 9000));

    let lost = Event {
        seq: 1,
        at_ms: 1,
        kind: EventKind::Delivered {
            messages: vec![id],
            answers: vec![],
        },
    };
    let mut queued = Queued::default();
    assert!(queued.lacks(&lost));
    let mut older = Queued::default();
    older.messages.insert(id, vec![Block::text("Also this")]);
    queued.is_older(older);
    assert!(!queued.lacks(&lost));
}

#[test]
fn a_restart_cuts_off_what_was_going_on_and_the_turn_goes_on_after_it() {
    let paused = EventKind::Paused {
        window: String::new(),
        until_ms: 3000,
        auto_resume: true,
        tries_again: false,
        cut_off: Some(CutOff::Meh),
    };
    let spans = traced(
        Ended::Failed,
        &[],
        vec![
            (1000, EventKind::TurnStarted),
            (2000, step("a", RUNNING, None)),
            (2500, paused),
            (5000, EventKind::TurnStarted),
            (
                9000,
                EventKind::turn_finished(
                    TurnEnd::Failed {
                        error: "It broke".into(),
                    },
                    Usage::default(),
                ),
            ),
        ],
    );
    let [tool] = named(&spans, "execute_tool Bash")[..] else {
        panic!("{spans:#?}")
    };
    assert_eq!(times(tool), (2000, 2500));
    assert_eq!(tool.failed.as_ref().unwrap().is, "restarted");
    let chats = named(&spans, "chat big");
    let all: Vec<_> = chats.iter().map(|chat| times(chat)).collect();
    assert_eq!(all, [(1000, 2000), (5000, 9000)]);
    let root = spans.last().unwrap();
    let failed = root.failed.as_ref().unwrap();
    assert_eq!(
        (failed.is, failed.why.as_deref()),
        ("agent_failed", Some("It broke"))
    );
}

#[test]
fn a_subthread_is_linked_to_the_trace_of_its_first_turn() {
    let below = ThreadId::made_at(2);
    let ended = EventKind::SubthreadFinished {
        thread: below,
        title: "Look".into(),
        summary: "Found it".into(),
        end: SubthreadEnd::Finished,
        waits_for_you: false,
    };
    let started = EventKind::SubthreadStarted {
        thread: below,
        title: "Look".into(),
        files: vec![],
    };
    let spans = traced(
        Ended::Finished,
        &[],
        vec![
            (900, ended),
            (1000, EventKind::TurnStarted),
            (2000, started),
            (9000, finished()),
        ],
    );
    let [starts] = named(&spans, "execute_tool thread_start")[..] else {
        panic!("{spans:#?}")
    };
    assert_eq!(starts.links, [first_turn_of(below)]);
    let theirs = Turn::new(
        About {
            used: TurnUsed {
                thread: below,
                ..used(Ended::Finished, &[])
            },
            agent: "",
            provider: "",
            project: None,
            title: String::new(),
        },
        1,
    );
    assert_eq!(theirs.ends().last().unwrap().id, starts.links[0].span);
    let heard = json_of(spans.last().unwrap(), "gen_ai.input.messages");
    assert_eq!(heard[0]["parts"][0]["content"], "Look\n\nFound it");
}
