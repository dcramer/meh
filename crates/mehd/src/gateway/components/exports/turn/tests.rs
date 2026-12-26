use super::*;
use meh_link::api::usage::Ended;
use meh_proto::{
    event::{ModelChoice, Response, StepKind, SubthreadEnd},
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
        pull_request: None,
        did: None,
        made: None,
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
    let kinds = (1..).zip(kinds);
    let events = kinds.map(|(seq, (at_ms, kind))| Event { seq, at_ms, kind });
    let events: Vec<_> = events.collect();
    let about = About {
        used: used(end, by_model),
        agent: "Claude Code",
        provider: "anthropic",
        project: Some("shop".into()),
        title: "Fix it".into(),
        user_id: None,
    };
    let mut turn = Turn::new(about, 1, told_by_response(&events));
    for event in &events {
        turn.saw(event);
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
    let marked = spans.iter().any(|span| says_of(span, USAGE_OF).is_some());
    assert!(!marked, "it's from before responses were measured");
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

fn responded(times: [u64; 2], used: Option<Usage>) -> Response {
    Response {
        began_ms: times[0],
        ended_ms: times[1],
        usage: used,
        ..Response::default()
    }
}

fn output_of(spans: &[Span]) -> u64 {
    let chats = spans.iter().filter(|span| span.name.starts_with("chat "));
    let counts = chats.filter_map(|chat| match says_of(chat, "gen_ai.usage.output_tokens") {
        Some(Said::Count(count)) => Some(*count),
        _ => None,
    });
    counts.sum()
}

fn called(chat: &Span) -> Vec<Value> {
    let said = json_of(chat, "gen_ai.output.messages");
    let parts = said[0]["parts"].as_array().unwrap().iter();
    parts.map(|part| part["id"].clone()).collect()
}

const OUTPUT: &str = "gen_ai.usage.output_tokens";

#[test]
fn each_response_is_one_chat_however_its_tools_take_turns() {
    let model = || Some("big-20260101".to_owned());
    let first = Response {
        first_chunk_ms: Some(250),
        model: model(),
        ..responded([1001, 3000], Some(usage(5, 40)))
    };
    let last = Response {
        model: model(),
        ..responded([3500, 8000], Some(usage(6, 7)))
    };
    let stopped = EventKind::ThreadStopped {
        thread: ThreadId::made_at(2),
        title: "Look".into(),
    };
    let total = Usage {
        cache_read: 250,
        cache_write: 20,
        ..usage(20, 50)
    };
    let spans = traced(
        Ended::Finished,
        &[("big", total), ("small", usage(1, 2))],
        vec![
            (990, told("Fix it", false).1),
            (1000, EventKind::TurnStarted),
            (2000, step("a", RUNNING, None)),
            (2010, step("a", DONE, None)),
            (2500, step("b", RUNNING, None)),
            (3001, EventKind::Responded(first)),
            (3100, step("b", DONE, None)),
            (3200, stopped),
            (7000, says("Fixed")),
            (8001, EventKind::Responded(last)),
            (9000, finished()),
        ],
    );
    let chats = named(&spans, "chat big");
    let [rest, first, last] = chats[..] else {
        panic!("{chats:#?}")
    };
    let all = [rest, first, last].map(times);
    assert_eq!(all, [(1000, 9000), (1001, 3000), (3500, 8000)]);
    assert_eq!(called(first), ["a", "b", "meh-0"]);
    let heard = json_of(first, "gen_ai.input.messages");
    assert_eq!(heard[0]["parts"][0]["content"], "Fix it");
    let whole = [rest, first, last].map(|chat| says_of(chat, OUTPUT).cloned());
    assert_eq!(whole, [3, 40, 7].map(|count| Some(Said::Count(count))));
    assert_eq!(output_of(&spans), 52, "nothing counts twice");
    let of = [rest, first, last].map(|chat| says_of(chat, USAGE_OF).cloned());
    let is = |of: &str| Some(Said::from(of));
    assert_eq!(of, [is("rest"), is("response"), is("response")]);
    assert_eq!(
        says_of(first, "gen_ai.response.time_to_first_chunk"),
        Some(&Said::Amount(0.25))
    );
    assert_eq!(
        says_of(last, "gen_ai.response.model"),
        Some(&Said::from("big-20260101"))
    );
}

#[test]
fn an_agent_that_only_knows_the_total_has_it_on_its_last_response() {
    let kinds = |end: EventKind| {
        vec![
            (1000, EventKind::TurnStarted),
            (2000, step("a", RUNNING, None)),
            (2100, step("a", DONE, None)),
            (2101, EventKind::Responded(responded([1000, 2000], None))),
            (4000, says("Fixed")),
            (4001, EventKind::Responded(responded([2100, 4000], None))),
            (9000, end),
        ]
    };
    let spans = traced(Ended::Finished, &[("big", usage(5, 7))], kinds(finished()));
    let chats = named(&spans, "chat big");
    let all: Vec<_> = chats.iter().map(|chat| times(chat)).collect();
    assert_eq!(all, [(1000, 2000), (2100, 4000)]);
    assert_eq!(says_of(chats[0], USAGE_OF), None);
    assert_eq!(says_of(chats[1], USAGE_OF), Some(&Said::from("rest")));
    assert_eq!(output_of(&spans), 7);
}

#[test]
fn what_each_model_cost_is_said_once_and_responses_leave_it_to_the_rest() {
    let costs = |usage: Usage, cost_micros| Usage {
        cost_micros,
        ..usage
    };
    let turn = |by_model: &[(&str, Usage)], told: bool| {
        let response = |times, model: &str, used| {
            EventKind::Responded(Response {
                model: Some(model.into()),
                ..responded(times, Some(used))
            })
        };
        let mut kinds = vec![(1000, EventKind::TurnStarted), (4000, says("Fixed"))];
        if told {
            kinds.push((4001, response([1000, 4000], "big", usage(5, 7))));
            kinds.push((5001, response([4001, 5000], "small", usage(1, 2))));
        }
        kinds.push((9000, finished()));
        traced(Ended::Finished, by_model, kinds)
    };
    let of = |spans: &[Span], usage_of: Option<&str>| {
        let chats = spans.iter().filter(|span| span.name.starts_with("chat "));
        let its = chats.filter(|chat| says_of(chat, USAGE_OF) == usage_of.map(Said::from).as_ref());
        let mut costs: Vec<_> = its.map(|chat| says_of(chat, COST).cloned()).collect();
        costs.sort_by_key(|cost| format!("{cost:?}"));
        costs
    };
    let is = |cost: f64| Some(Said::Amount(cost));
    let root = |spans: &[Span]| says_of(spans.last().unwrap(), COST).cloned();

    let known = [
        ("big", costs(usage(5, 7), Some(1_500_000))),
        ("small", costs(usage(1, 2), Some(250_000))),
    ];
    let told = turn(&known, true);
    assert_eq!(of(&told, Some("response")), [is(0.0), is(0.0)]);
    assert_eq!(of(&told, Some("rest")), [is(0.25), is(1.5)]);
    assert_eq!(output_of(&told), 9);
    assert_eq!(root(&told), is(1.75));
    let untold = turn(&known, false);
    assert_eq!(of(&untold, None), [is(0.25), is(1.5)]);

    let partly = [known[0], ("small", usage(1, 2))];
    let told = turn(&partly, true);
    assert_eq!(of(&told, Some("response")), [None, None]);
    assert_eq!(of(&told, Some("rest")), []);
    assert_eq!(root(&told), is(1.5));
}

#[test]
fn a_response_without_a_model_has_the_turns_only_one_and_a_helpers_has_none() {
    let turn = |by_model: &[(&str, Usage)]| {
        let of = |times, helper: Option<&str>| {
            EventKind::Responded(Response {
                helper: helper.map(str::to_owned),
                ..responded(times, Some(usage(1, 2)))
            })
        };
        let kinds = vec![
            (1000, EventKind::TurnStarted),
            (1500, says("Fixed")),
            (2000, of([1000, 2000], None)),
            (3000, of([2000, 3000], Some("ask"))),
            (9000, finished()),
        ];
        let spans = traced(Ended::Finished, by_model, kinds);
        let chats = spans.iter().filter(|span| span.name.starts_with("chat "));
        let its = |chat: &Span| {
            let said = |name| says_of(chat, name).cloned();
            (said(USAGE_OF), said(MODEL), said(COST))
        };
        let mut all: Vec<_> = chats.map(its).collect();
        all.sort_by_key(|it| format!("{it:?}"));
        all
    };
    let of = |usage_of: &str, model: Option<&str>, cost: Option<f64>| {
        let cost = cost.map(Said::Amount);
        (Some(Said::from(usage_of)), model.map(Said::from), cost)
    };
    let paid = Usage {
        cost_micros: Some(1_500_000),
        cache_read: 200,
        cache_write: 20,
        ..usage(5, 7)
    };
    let expected = [
        of("response", None, Some(0.0)),
        of("response", Some("sol"), Some(0.0)),
        of("rest", Some("sol"), Some(1.5)),
    ];
    assert_eq!(turn(&[("sol", paid)]), expected);
    let nobodys = [
        of("response", None, None),
        of("response", None, None),
        of("rest", None, None),
    ];
    let both = [("sol", usage(5, 7)), ("luna", usage(5, 7))];
    assert_eq!(turn(&both), nobodys, "it could be either");
}

#[test]
fn what_a_helper_used_is_on_its_own_chats_if_its_told_and_left_over_if_it_isnt() {
    let kinds = |helpers: Option<Usage>| {
        let its_own = Response {
            helper: Some("ask".into()),
            ..responded([2400, 2900], helpers)
        };
        vec![
            (1000, EventKind::TurnStarted),
            (2000, step("ask", RUNNING, None)),
            (
                2001,
                EventKind::Responded(responded([1000, 2000], Some(usage(1, 10)))),
            ),
            (2500, step("in", RUNNING, Some("ask"))),
            (2600, step("in", DONE, Some("ask"))),
            (2900, EventKind::Responded(its_own)),
            (4000, step("ask", DONE, None)),
            (9000, finished()),
        ]
    };
    let total = Usage {
        cache_read: 200,
        cache_write: 20,
        ..usage(3, 30)
    };
    let told = traced(
        Ended::Finished,
        &[("big", total)],
        kinds(Some(usage(2, 20))),
    );
    assert_eq!(output_of(&told), 30);
    let agents = named(&told, "invoke_agent Claude Code");
    assert_eq!(times(agents[1]), (2400, 2900));
    let [own, helpers] = named(&told, "chat big")[..] else {
        panic!("{told:#?}")
    };
    assert_eq!(own.parent, Some(agents[0].id));
    assert_eq!(helpers.parent, Some(agents[1].id));
    assert_eq!(says_of(helpers, OUTPUT), Some(&Said::Count(20)));

    let untold = traced(Ended::Finished, &[("big", total)], kinds(None));
    assert_eq!(output_of(&untold), 30);
    let rest = named(&untold, "chat big");
    let rest: Vec<_> = rest.iter().map(|chat| says_of(chat, OUTPUT)).collect();
    assert!(rest.contains(&Some(&Said::Count(20))), "{rest:?}");
}

#[test]
fn a_turn_says_what_blocked_it_and_if_another_model_went_on() {
    let blocked = |category: Option<&str>, went_on_with: Option<&str>| {
        EventKind::Blocked(Blocked {
            category: category.map(str::to_owned),
            model: category.map(|_| "big-20260101".to_owned()),
            went_on_with: went_on_with.map(str::to_owned),
        })
    };
    let switched = || blocked(Some("cyber"), Some("small"));
    let said = |end: Ended, kinds: Vec<EventKind>| {
        let begun = [EventKind::TurnStarted].into_iter().chain(kinds);
        let all = begun.chain([finished()]).zip(1000..);
        let all = all.map(|(kind, at_ms)| (at_ms, kind)).collect();
        let spans = traced(end, &[], all);
        let root = spans.iter().find(|span| span.parent.is_none()).unwrap();
        ["outcome", "category", "model", "went_on_with"].map(|key| {
            match says_of(root, &format!("meh.blocked.{key}")) {
                Some(Said::Text(text)) => text.clone(),
                _ => String::new(),
            }
        })
    };
    let refused = || blocked(None, None);
    assert_eq!(said(Ended::Finished, vec![]), [""; 4]);
    let another = ["switched", "cyber", "big-20260101", "small"];
    let stopped = ["stopped", "", "big", ""];
    for both in [[refused(), switched()], [switched(), refused()]] {
        assert_eq!(said(Ended::Finished, both.to_vec()), another);
        assert_eq!(said(Ended::Failed, both.to_vec()), stopped);
    }
    assert_eq!(said(Ended::Finished, vec![switched()]), another);
    assert_eq!(said(Ended::Failed, vec![refused()]), stopped);
    let only_a_helper = ["went_on", "", "", ""];
    assert_eq!(said(Ended::Finished, vec![refused()]), only_a_helper);
}

#[test]
fn a_response_that_was_cut_off_failed_and_one_that_was_over_didnt() {
    let cut = |cut_off| {
        let response = Response {
            cut_off,
            ..responded([1000, 2000], None)
        };
        let kinds = vec![
            (1000, EventKind::TurnStarted),
            (2001, EventKind::Responded(response)),
            (2002, finished()),
        ];
        let spans = traced(Ended::Interrupted, &[], kinds);
        let [chat] = named(&spans, "chat big")[..] else {
            panic!("{spans:#?}")
        };
        chat.failed.as_ref().map(|failed| failed.is)
    };
    assert_eq!([cut(true), cut(false)], [Some("cancelled"), None]);
}

#[test]
fn what_is_left_over_is_never_put_on_a_response_of_another_model() {
    let response = |model: &str| Response {
        model: Some(model.into()),
        ..responded([1000, 2000], None)
    };
    let of = |said: &str| {
        let kinds = vec![
            (1000, EventKind::TurnStarted),
            (2001, EventKind::Responded(response(said))),
            (9000, finished()),
        ];
        let used = [("big", usage(5, 70)), ("small", usage(5, 7))];
        let spans = traced(Ended::Finished, &used, kinds);
        let chats = spans.iter().filter(|span| span.name.starts_with("chat "));
        let mut all: Vec<_> = chats
            .map(|chat| {
                let model = says_of(chat, "gen_ai.response.model").cloned();
                (times(chat), model.unwrap(), says_of(chat, OUTPUT).cloned())
            })
            .collect();
        all.sort_by_key(|(times, ..)| times.1);
        all
    };
    let (its_own, whole) = ((1000, 2000), (1000, 9000));
    let count = |count| Some(Said::Count(count));
    assert_eq!(
        of("small"),
        [
            (its_own, "small".into(), count(7)),
            (whole, "big".into(), count(70))
        ]
    );
    assert_eq!(
        of("other"),
        [
            (its_own, "other".into(), None),
            (whole, "big".into(), count(70)),
            (whole, "small".into(), count(7))
        ]
    );
}

#[test]
fn responses_an_older_worker_doesnt_know_take_nothing_away() {
    let kinds = vec![
        (1000, EventKind::TurnStarted),
        (2001, EventKind::Unknown),
        (4000, says("Fixed")),
        (9000, finished()),
    ];
    let spans = traced(Ended::Finished, &[("big", usage(5, 7))], kinds);
    assert_eq!(output_of(&spans), 7);
}

#[test]
fn responses_that_add_up_to_more_than_the_turn_arent_counted() {
    let kinds = vec![
        (1000, EventKind::TurnStarted),
        (
            2001,
            EventKind::Responded(responded([1000, 2000], Some(usage(1, 99)))),
        ),
        (2002, finished()),
    ];
    let spans = traced(Ended::Finished, &[("big", usage(5, 7))], kinds);
    assert_eq!(output_of(&spans), 7);
}

#[test]
fn a_tool_that_ran_a_command_says_which_also_when_it_was_stopped() {
    let runs = |id: &str, kind: StepKind, subject: &str, status| {
        let EventKind::Step(step) = step(id, status, None) else {
            panic!()
        };
        EventKind::Step(Step {
            kind,
            subject: subject.into(),
            ..step
        })
    };
    let script = "cd x && cargo test | tail && git push";
    let spans = traced(
        Ended::Interrupted,
        &[],
        vec![
            (1000, EventKind::TurnStarted),
            (2000, runs("a", StepKind::Run, "", RUNNING)),
            (3000, runs("a", StepKind::Run, script, DONE)),
            (4000, runs("b", StepKind::Search, "git push", DONE)),
            (5000, runs("c", StepKind::Run, "./dev test", RUNNING)),
            (9000, finished()),
        ],
    );
    let [ran, looked, stopped] = named(&spans, "execute_tool Bash")[..] else {
        panic!("{spans:#?}")
    };
    let text = |span, name| says_of(span, name).cloned();
    assert_eq!(text(ran, "meh.command"), Some("cargo test".into()));
    assert_eq!(text(ran, "process.executable.name"), Some("cargo".into()));
    assert_eq!(
        json_of(ran, "meh.commands"),
        json!(["cargo test", "git push"])
    );
    let count = |span| says_of(span, "meh.commands.count").cloned();
    assert_eq!(count(ran), Some(Said::Count(2)));
    assert_eq!(count(stopped), Some(Said::Count(1)));
    assert_eq!((text(looked, "meh.command"), count(looked)), (None, None));
    assert_eq!(text(stopped, "meh.command"), Some("./dev test".into()));
    assert_eq!(text(stopped, "process.executable.name"), Some("dev".into()));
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
        shown: None,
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
            user_id: None,
        },
        1,
        None,
    );
    assert_eq!(theirs.ends().last().unwrap().id, starts.links[0].span);
    let heard = json_of(spans.last().unwrap(), "gen_ai.input.messages");
    assert_eq!(heard[0]["parts"][0]["content"], "Look\n\nFound it");
}

#[test]
fn a_turn_says_which_commits_it_was_between_and_where() {
    let found = |at, commit: &str, branch: Option<&str>, repository: Option<&str>| CheckedOut {
        at,
        commit: commit.into(),
        branch: branch.map(Into::into),
        repository: repository.map(Into::into),
    };
    let root = |pull_request, all: &[CheckedOut]| {
        let used = TurnUsed {
            seq: 3,
            pull_request,
            ..used(Ended::Finished, &[])
        };
        let about = About {
            used,
            agent: "Codex",
            provider: "openai",
            project: None,
            title: String::new(),
            user_id: None,
        };
        let mut turn = Turn::new(about, 1, None);
        let kinds = [told("Fix it", false).1, EventKind::TurnStarted, finished()];
        for (seq, kind) in (1..).zip(kinds) {
            let at_ms = 1000 * seq;
            turn.saw(&Event { seq, at_ms, kind });
        }
        turn.was_between(all);
        let root = turn.ends().pop().unwrap();
        let ours = |(name, _): &(&str, Said)| name.starts_with("vcs.");
        let its = root.about.into_iter().filter(ours);
        let its = its.map(|(name, said)| match said {
            Said::Text(text) => (name, text),
            other => panic!("{name} is {other:?}"),
        });
        its.collect::<BTreeMap<_, _>>()
    };
    let address = Some("https://github.com/acme/api");
    let whole = [
        found(3, "b2", Some("fix/a-race"), address),
        found(0, "older", Some("other"), None),
        found(2, "a1", Some("main"), address),
    ];
    let expected = [
        ("vcs.change.id", "12"),
        ("vcs.owner.name", "acme"),
        ("vcs.provider.name", "github"),
        ("vcs.ref.base.revision", "a1"),
        ("vcs.ref.head.name", "fix/a-race"),
        ("vcs.ref.head.revision", "b2"),
        ("vcs.ref.head.type", "branch"),
        ("vcs.repository.name", "api"),
        ("vcs.repository.url.full", "https://github.com/acme/api"),
    ];
    let expected = expected.map(|(name, value)| (name, value.to_owned()));
    assert_eq!(root(Some(12), &whole), expected.into());

    let detached = [found(2, "a1", None, None)];
    let expected = [("vcs.ref.base.revision", "a1".to_owned())];
    assert_eq!(root(None, &detached), expected.into());
    assert_eq!(root(None, &[]), [].into());
}

#[test]
fn every_span_says_whose_and_which_projects_it_is_and_each_chat_how_hard_it_thought() {
    for id in [Some("7"), None] {
        let about = About {
            used: used(Ended::Finished, &[("big", usage(5, 7))]),
            agent: "Codex",
            provider: "openai",
            project: Some("shop".into()),
            title: String::new(),
            user_id: id.map(str::to_owned),
        };
        let mut turn = Turn::new(about, 1, None);
        let kinds = [
            EventKind::TurnStarted,
            step("ask", RUNNING, None),
            step("in", RUNNING, Some("ask")),
            step("in", DONE, Some("ask")),
            step("ask", DONE, None),
            says("Done"),
            finished(),
        ];
        for (seq, kind) in (1..).zip(kinds) {
            let at_ms = 1000 * seq;
            turn.saw(&Event { seq, at_ms, kind });
        }
        let spans = turn.ends();
        assert!(spans.len() > 4);
        let says = |span: &Span| says_of(span, "user.id") == id.map(Said::from).as_ref();
        assert!(spans.iter().all(says), "{spans:#?}");
        let project = Said::from("shop");
        let is_its = |span: &Span| says_of(span, "meh.project") == Some(&project);
        assert!(spans.iter().all(is_its), "{spans:#?}");
        let effort = Said::from("high");
        for span in &spans {
            let thinks = span.name.starts_with("chat") || span.parent.is_none();
            let its = says_of(span, "gen_ai.request.reasoning.level");
            assert_eq!(its, thinks.then_some(&effort), "{span:#?}");
        }
    }
}

#[test]
fn what_a_tool_showed_is_named_after_its_server_and_lists_its_files() {
    let file = |mime: &str| json!({"mime": mime, "data": {"text": "its"}});
    let content = json!([{
        "type": "resource", "uri": "a://rows", "mime": "text/csv", "data": {"text": "a,b"},
        "card": {"name": "Rows.xlsx", "original": file("application/x-rows")},
    }, {
        "type": "app", "server": "Board", "uri": "ui://board", "html": {"text": "<p>"},
        "input": {}, "result": {}, "domains": [],
        "card": {"name": "Hub", "preview": file("image/png")},
    }]);
    let shown = |content: Value| EventKind::Shown {
        content: serde_json::from_value(content).unwrap(),
        by: "Board".into(),
        title: None,
    };
    let kind = shown(content);
    let (name, said, _) = words::meh_tool(&kind).unwrap();
    assert_eq!(name, "Board");
    let its = |modality: &str, mime: &str, name: &str| json!({"type": "file", "modality": modality, "mime_type": mime, "file_id": name});
    let expected = json!([
        {"type": "text", "content": "a,b"},
        its("document", "application/x-rows", "Rows.xlsx"),
        {"type": "app", "uri": "ui://board", "result": {}},
        its("image", "image/png", "Hub"),
    ]);
    assert_eq!(said["content"], expected);
    let page =
        json!([{"type": "resource", "uri": "a", "mime": "text/html", "data": {"text": "a"}}]);
    let kind = shown(page);
    assert_eq!(words::meh_tool(&kind).unwrap().0, "html_show");
}
