use crate::replay::Case;
use meh_harness::fuzz_helpers::spoil;
use rand::{RngExt, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use serde_json::{Value, json};
use std::ops::Range;

const SIGNED_OUT: i64 = -32000;
const NOT_FOUND: i64 = -32002;
const INTERNAL: i64 = -32603;
const QUOTA: &str = "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 47h1m5s.";

fn case(name: &str, steps: impl IntoIterator<Item = Value>) -> Case {
    let opens = [
        json!({"meh": {"id": 1, "method": "session/new", "params": {}}}),
        json!({"agy": {"id": 1, "result": {"sessionId": "s"}}}),
    ];
    at_a_pace(name, opens.into_iter().chain(steps))
}

fn at_a_pace(name: &str, steps: impl IntoIterator<Item = Value>) -> Case {
    let mut at_ms = 0;
    let steps = steps.into_iter().map(|mut step| {
        at_ms += step["after_ms"].as_u64().unwrap_or(10);
        step["at_ms"] = json!(at_ms);
        step
    });
    Case {
        name: name.to_owned(),
        is_odd: false,
        steps: steps.collect(),
    }
}

fn prompt(id: u64) -> Value {
    let params = json!({"prompt": [{"type": "text", "text": format!("Do {id}")}]});
    json!({"meh": {"id": id, "method": "session/prompt", "params": params},
        "handover": format!("h-{id}")})
}

fn steer(id: u64) -> Value {
    let mut step = prompt(id);
    step["steers"] = json!(true);
    step
}

fn cancel() -> Value {
    json!({"meh": {"method": "session/cancel", "params": {}}})
}

fn after(ms: u64, mut step: Value) -> Value {
    step["after_ms"] = json!(ms);
    step
}

fn reply(id: u64, result: Value) -> Value {
    json!({"agy": {"id": id, "result": result}})
}

fn over(id: u64) -> Value {
    ends(id, "end_turn")
}

fn ends(id: u64, reason: &str) -> Value {
    reply(id, json!({"stopReason": reason}))
}

fn refuses(id: u64, code: i64, message: &str) -> Value {
    json!({"agy": {"id": id, "error": {"code": code, "message": message}}})
}

fn update(update: Value) -> Value {
    json!({"agy": {"method": "session/update", "params": {"sessionId": "s", "update": update}}})
}

fn writes(id: Option<&str>, text: &str) -> Value {
    update(
        json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
        "content": {"type": "text", "text": text}}),
    )
}

fn thinks(text: &str) -> Value {
    update(
        json!({"sessionUpdate": "agent_thought_chunk", "messageId": "step-1",
        "content": {"type": "text", "text": text}}),
    )
}

fn uses() -> Value {
    update(json!({"sessionUpdate": "usage_update", "used": 100, "size": 1000}))
}

fn call(id: &str, more: Value) -> Value {
    tool("tool_call", id, more)
}

fn tool(kind: &str, id: &str, more: Value) -> Value {
    let mut fields = json!({"sessionUpdate": kind, "toolCallId": id});
    let its = fields.as_object_mut().unwrap();
    its.extend(more.as_object().unwrap().clone());
    update(fields)
}

fn runs(id: &str) -> Value {
    call(
        id,
        json!({"name": "run_command", "title": "make", "kind": "execute",
        "status": "in_progress", "rawInput": {"CommandLine": "make"}}),
    )
}

fn ran(id: &str) -> Value {
    tool("tool_call_update", id, json!({"status": "completed"}))
}

fn schedules(id: &str, status: &str) -> Value {
    call(
        id,
        json!({"name": "schedule", "title": "Run schedule", "status": status}),
    )
}

fn asks(id: u64, tool_call: Option<&str>, properties: Value) -> Value {
    let schema = json!({"type": "object", "properties": properties});
    json!({"agy": {"id": id, "method": "elicitation/create", "params": {"sessionId": "s",
        "mode": "form", "message": "Which?", "toolCallId": tool_call, "requestedSchema": schema}}})
}

fn port() -> Value {
    json!({"q1": {"type": "string", "title": "Port?", "oneOf":
        [{"const": "1", "title": "7433"}, {"const": "2", "title": "8080"}]}})
}

fn question_call(status: &str) -> Value {
    call(
        "q",
        json!({"name": "ask_question", "title": "Run ask_question", "kind": "other",
        "status": status}),
    )
}

fn answers(text: &str) -> Value {
    json!({"answers": text})
}

fn permission(id: u64, kinds: &[&str]) -> Value {
    let options = kinds
        .iter()
        .map(|kind| json!({"optionId": kind, "kind": kind}));
    let options: Vec<_> = options.collect();
    json!({"agy": {"id": id, "method": "session/request_permission",
        "params": {"sessionId": "s", "options": options}}})
}

fn dies() -> Value {
    json!({"agy_ended": true})
}

fn resumes(replies: &[(&str, Value)]) -> Vec<Value> {
    let asks = json!({"meh": {"id": 1, "method": "session/resume", "params": {"sessionId": "s"}}});
    let replies = replies.iter().map(|(method, reply)| {
        let mut reply = json!({"agy": reply, "replies_to": method});
        reply["agy"]["id"] = json!(0);
        reply
    });
    [asks].into_iter().chain(replies).collect()
}

fn refusal(code: i64) -> Value {
    json!({"error": {"code": code, "message": "no such session"}})
}

fn two_questions_of_which_it_takes_one() -> Case {
    case(
        "two questions of which it takes one",
        [
            prompt(2),
            writes(None, "Hm."),
            asks(90, Some("a"), port()),
            asks(91, Some("b"), port()),
            answers("7433"),
            answers("8080"),
            call("a", json!({"title": "a", "status": "in_progress"})),
            ran("a"),
            writes(None, "Go on."),
            call("b", json!({"title": "b", "status": "in_progress"})),
            ran("b"),
            over(2),
        ],
    )
}

pub fn a_choice_of_numbers() -> Case {
    let choice = json!({"n": {"type": "integer", "oneOf": [{"const": 1, "title": "One"},
        {"const": 2, "title": "Two"}]}});
    case(
        "a choice of numbers",
        [
            prompt(2),
            writes(None, "Hm."),
            asks(90, None, choice),
            answers("2"),
            over(2),
        ],
    )
}

fn a_first_prompt_that_fails_while_a_steer_runs() -> Case {
    case(
        "a first prompt that fails while a steer runs",
        [
            prompt(2),
            writes(None, "Hm."),
            asks(90, Some("a"), port()),
            answers("8080"),
            steer(3),
            refuses(2, INTERNAL, "broke"),
            writes(None, " Still here."),
            over(3),
        ],
    )
}

fn while_it_switches_models(step: Value) -> Vec<Value> {
    let config = |model: &str| {
        json!({"configOptions": [{"id": "model", "currentValue": model, "options":
            [{"value": "flash"}, {"value": "pro"}]}]})
    };
    let mut opened = config("flash");
    opened["sessionId"] = json!("s");
    let mut chooses = prompt(2);
    chooses["choice"] = json!("pro");
    vec![
        json!({"meh": {"id": 1, "method": "session/new", "params": {}}}),
        json!({"agy": {"id": 1, "result": opened}}),
        chooses,
        step,
        json!({"agy": {"id": 0, "result": config("pro")},
            "replies_to": "session/set_config_option"}),
    ]
}

pub fn a_stop_while_it_switches_models() -> Case {
    at_a_pace(
        "a stop while it switches models",
        while_it_switches_models(cancel()),
    )
}

pub fn a_steer_it_cant_give_back_while_it_switches_models() -> Case {
    let mut steps = while_it_switches_models(steer(3));
    steps.insert(4, json!({"gives_back": "h-3"}));
    steps.extend([uses(), writes(None, "Hi."), over(2), over(3)]);
    at_a_pace("a steer it cant give back while it switches models", steps)
}

pub fn synthetic() -> Vec<Case> {
    let two_answers = || {
        vec![
            prompt(2),
            writes(None, "Hm."),
            asks(90, Some("a"), port()),
            asks(91, Some("b"), port()),
            answers("7433"),
            answers("8080"),
            ran("a"),
        ]
    };
    let ends_with = |more: Vec<Value>| two_answers().into_iter().chain(more);
    let mut cases = vec![
        two_questions_of_which_it_takes_one(),
        a_first_prompt_that_fails_while_a_steer_runs(),
        case(
            "a stop after it took one of two answers",
            ends_with(vec![cancel(), writes(None, "Bye."), ends(2, "cancelled")]),
        ),
        case(
            "it dies after it took one of two answers",
            ends_with(vec![dies()]),
        ),
        case(
            "a turn ends before it took the second answer",
            ends_with(vec![over(2)]),
        ),
        case(
            "a question after an answer it has yet to take",
            [
                prompt(2),
                writes(None, "Hm."),
                asks(90, Some("a"), port()),
                answers("7433"),
                asks(91, Some("b"), port()),
                ran("a"),
                answers("8080"),
                ran("b"),
                over(2),
            ],
        ),
        case("permission", {
            let asks = [
                permission(90, &["allow_always", "allow_once"]),
                permission(91, &["allow_always"]),
                permission(92, &["reject_once"]),
            ];
            let mut steps = vec![permission(89, &["allow_once"]), prompt(2), runs("a")];
            steps.extend(asks);
            steps.extend([cancel(), permission(93, &["allow_once"]), over(2)]);
            steps
        }),
        case(
            "a method it doesnt have",
            [
                prompt(2),
                json!({"agy": {"id": 90, "method": "fs/read_text_file", "params": {}}}),
                over(2),
            ],
        ),
        case(
            "a limit",
            [prompt(2), runs("a"), refuses(2, INTERNAL, QUOTA)],
        ),
        case("a limit at once", [prompt(2), refuses(2, INTERNAL, QUOTA)]),
        case(
            "an error",
            [
                prompt(2),
                writes(None, "Hm."),
                refuses(2, INTERNAL, "it broke"),
                prompt(3),
                over(3),
            ],
        ),
        case(
            "an error at once",
            [
                prompt(2),
                refuses(2, INTERNAL, "it broke"),
                prompt(3),
                over(3),
            ],
        ),
        case("signed out", [prompt(2), refuses(2, SIGNED_OUT, "Sign in")]),
        case(
            "busy",
            [
                prompt(2),
                runs("a"),
                steer(3),
                refuses(3, INTERNAL, "busy"),
                steer(4),
                refuses(4, INTERNAL, "busy"),
                ran("a"),
                over(2),
            ],
        ),
        case(
            "a refused steer",
            [
                prompt(2),
                runs("a"),
                steer(3),
                refuses(3, -32602, "no"),
                over(2),
            ],
        ),
        case("a steer without a turn", [steer(2)]),
        case("an interrupt without a turn", [cancel()]),
        case(
            "a steer after an interrupt",
            [
                prompt(2),
                runs("a"),
                cancel(),
                steer(3),
                ends(2, "cancelled"),
            ],
        ),
        case(
            "ids",
            [
                prompt(2),
                writes(Some("m"), "\n\nOne"),
                writes(Some("m"), " two."),
                writes(Some("n"), "Three."),
                runs("a"),
                ran("a"),
                writes(Some("n"), "Four.\n"),
                uses(),
                writes(None, "Five."),
                over(2),
                prompt(3),
                writes(Some("m"), "Six."),
                over(3),
            ],
        ),
        case(
            "blank",
            [
                prompt(2),
                writes(Some("m"), "\n"),
                writes(Some("m"), " \n"),
                runs("a"),
                writes(Some("m"), " "),
                over(2),
            ],
        ),
        case(
            "thoughts",
            [
                prompt(2),
                thinks(""),
                thinks("**Plan**\n\nFirst I look around. "),
                thinks("Then I fix it."),
                runs("a"),
                thinks("Again."),
                writes(None, "Done."),
                over(2),
            ],
        ),
        case(
            "tools",
            [
                prompt(2),
                tool("tool_call_update", "x", json!({"status": "completed"})),
                call("a", json!({"title": "", "name": "odd", "kind": "other"})),
                call(
                    "b",
                    json!({"title": "Look", "kind": "read", "status": "pending",
                    "locations": [{"path": "/work/a.rs"}, {"path": "/work/a.rs"}, {"path": "/etc/b"}]}),
                ),
                call(
                    "c",
                    json!({"title": "Get", "kind": "fetch", "status": "completed", "rawOutput": "text"}),
                ),
                call("d", json!({"title": "Hm", "kind": "think"})),
                call(
                    "e",
                    json!({"title": "Go", "kind": "search", "rawOutput": {"output": ""}}),
                ),
                call(
                    "f",
                    json!({"title": "Drop", "kind": "delete", "rawInput": {"Path": "/work/old"}}),
                ),
                call("g", json!({"title": "Odd", "kind": "newer"})),
                call("h", json!({"title": "mcp_linear_find", "kind": "other"})),
                call("i", json!({"name": "mcp_meh_user_ask", "title": "ask"})),
                call(
                    "j",
                    json!({"name": "mcp_meh_connectors_linear_find", "title": "find", "rawInput": {"q": 1}}),
                ),
                call(
                    "k",
                    json!({"name": "call_mcp", "title": "find", "rawInput": {"ServerName": "x"}}),
                ),
                tool(
                    "tool_call_update",
                    "b",
                    json!({"title": "Looked", "kind": null}),
                ),
                tool("tool_call_update", "e", json!({"content": []})),
                over(2),
                tool("tool_call_update", "a", json!({"status": "completed"})),
            ],
        ),
        case(
            "diffs",
            [
                prompt(2),
                call(
                    "a",
                    json!({"title": "Edit", "kind": "edit", "status": "completed", "content": [
                    {"type": "diff", "path": "/work/a.rs", "oldText": "a\nb\nc\n", "newText": "a\nx\ny\nc\n"},
                    {"type": "diff", "path": "/work/b.rs", "newText": "--- one\n@@ two\n+ three\n"},
                    {"type": "diff", "path": "/work/a.rs", "oldText": "same", "newText": "same"},
                    {"type": "diff", "path": "/work/a.rs", "oldText": "q\nr", "newText": ""},
                    {"type": "content", "content": {"type": "text", "text": "ok"}},
                    {"type": "content", "content": {"type": "image", "mimeType": "image/png", "data": "YQ=="}},
                    {"type": "content", "content": {"type": "resource_link", "uri": "file:///a", "name": "a"}}]}),
                ),
                over(2),
            ],
        ),
        case(
            "a native plan and a title",
            [
                prompt(2),
                writes(None, "Hm"),
                update(json!({"sessionUpdate": "plan", "entries": [
                    {"content": "One", "status": "completed", "priority": "high"},
                    {"content": "Two", "status": "in_progress"}, {"content": "Three"}, {}]})),
                writes(None, "m."),
                update(json!({"sessionUpdate": "session_info_update", "title": "Name"})),
                over(2),
                update(json!({"sessionUpdate": "session_info_update", "title": "Another"})),
            ],
        ),
        case("other updates", {
            let kinds = [
                "user_message_chunk",
                "available_commands_update",
                "current_mode_update",
                "newer",
            ];
            let others = kinds.map(|kind| update(json!({"sessionUpdate": kind, "content": {}})));
            [prompt(2)].into_iter().chain(others).chain([over(2)])
        }),
        case("another sessions update", {
            let mut other = writes(None, "Not mine.");
            other["agy"]["params"]["sessionId"] = json!("other");
            [prompt(2), other, over(2)]
        }),
        case(
            "a form it cant show",
            [
                asks(89, None, port()),
                prompt(2),
                json!({"agy": {"id": 90, "method": "elicitation/create", "params":
                    {"sessionId": "s", "mode": "url", "url": "https://example.com", "message": "Go"}}}),
                asks(91, None, json!({})),
                json!({"agy": {"id": 92, "method": "elicitation/create", "params":
                    {"sessionId": "other", "requestedSchema": {"properties": port()}}}}),
                cancel(),
                asks(93, None, port()),
                ends(2, "cancelled"),
            ],
        ),
        case(
            "an answer it cant take",
            [
                prompt(2),
                question_call("in_progress"),
                asks(
                    90,
                    Some("q"),
                    json!({"n": {"type": "integer", "minimum": 1, "maximum": 3}}),
                ),
                answers("many"),
                answers("9"),
                answers("2"),
                question_call("completed"),
                writes(None, "Two."),
                over(2),
            ],
        ),
        case(
            "a question that fails",
            [
                prompt(2),
                question_call("in_progress"),
                asks(90, Some("q"), port()),
                answers("8080"),
                tool("tool_call_update", "q", json!({"status": "failed"})),
                over(2),
            ],
        ),
        case(
            "a question that wasnt elicited",
            [
                prompt(2),
                question_call("in_progress"),
                question_call("completed"),
                over(2),
            ],
        ),
        case(
            "an open question as the turn ends",
            [prompt(2), asks(90, None, port()), over(2)],
        ),
        case(
            "half a form as it dies",
            [
                prompt(2),
                asks(
                    90,
                    None,
                    json!({"a": {"type": "string"}, "b": {"type": "string"}}),
                ),
                answers("one"),
                dies(),
            ],
        ),
        case(
            "an answer nobody confirmed as it dies",
            [
                prompt(2),
                asks(90, Some("q"), port()),
                answers("8080"),
                dies(),
            ],
        ),
        case(
            "a steer while a question waits",
            [
                prompt(2),
                asks(90, None, port()),
                steer(3),
                answers("8080"),
                over(2),
                writes(None, "Both."),
                over(3),
            ],
        ),
        case(
            "a schedule keeps it",
            [
                prompt(2),
                schedules("s1", "in_progress"),
                over(2),
                after(700_000, schedules("s1", "completed")),
                after(700_000, uses()),
            ],
        ),
        case(
            "a workflow keeps it",
            [
                prompt(2),
                call(
                    "w",
                    json!({"name": "run_workflow", "title": "Run it", "status": "completed"}),
                ),
                over(2),
                after(700_000, uses()),
                after(86_400_000, uses()),
            ],
        ),
        case(
            "it starts itself and settles",
            [
                prompt(2),
                over(2),
                after(5_000, writes(None, "I noticed something.")),
                uses(),
                after(3_000, uses()),
            ],
        ),
        case(
            "it starts itself and goes on",
            [
                prompt(2),
                over(2),
                runs("a"),
                after(60_000, ran("a")),
                after(60_000, writes(None, "Still at it.")),
                after(700_000, uses()),
            ],
        ),
        case(
            "it starts itself and is steered",
            [
                prompt(2),
                over(2),
                runs("a"),
                steer(3),
                ran("a"),
                writes(None, "I read it."),
                over(3),
            ],
        ),
        case(
            "it starts itself and takes no steer",
            [
                prompt(2),
                over(2),
                runs("a"),
                steer(3),
                refuses(3, INTERNAL, "busy"),
                ran("a"),
                writes(None, "Done."),
                uses(),
                after(3_000, prompt(4)),
                over(4),
            ],
        ),
        case(
            "it starts itself and is interrupted",
            [
                prompt(2),
                over(2),
                runs("a"),
                cancel(),
                ran("a"),
                after(5_000, writes(None, "Later.")),
                after(3_000, prompt(3)),
                over(3),
            ],
        ),
        case(
            "it starts itself and you send",
            [
                prompt(2),
                over(2),
                runs("a"),
                prompt(3),
                ran("a"),
                writes(None, "Done."),
                over(3),
            ],
        ),
        case(
            "it starts itself and asks",
            [
                prompt(2),
                over(2),
                writes(None, "Hm."),
                asks(90, None, port()),
                after(5_000, answers("8080")),
                writes(None, "Thanks."),
                uses(),
                after(5_000, uses()),
            ],
        ),
        case("it dies between turns", [prompt(2), over(2), dies()]),
        case("it dies before it began", [prompt(2), dies()]),
        case(
            "it dies on its own",
            [prompt(2), over(2), runs("a"), dies()],
        ),
        case(
            "it dies after an interrupt",
            [prompt(2), writes(None, "Hm."), cancel(), dies()],
        ),
        case(
            "the first prompt ends after a steer",
            [
                prompt(2),
                runs("a"),
                steer(3),
                over(2),
                steer(4),
                over(3),
                cancel(),
                ends(4, "cancelled"),
            ],
        ),
        case(
            "words at a step",
            [
                prompt(2),
                writes(None, "It is a built-in "),
                steer(3),
                uses(),
                writes(None, "updater. "),
                uses(),
                writes(None, "Next."),
                over(2),
                over(3),
            ],
        ),
        at_a_pace("a session thats gone", {
            let gone = refusal(NOT_FOUND);
            resumes(&[("session/resume", gone.clone()), ("session/load", gone)])
        }),
        at_a_pace("a session it cant resume", {
            let broke = refusal(INTERNAL);
            resumes(&[
                ("session/resume", broke),
                ("session/load", json!({"result": {}})),
            ])
        }),
        at_a_pace(
            "a resume it takes",
            resumes(&[("session/resume", json!({"result": {}}))])
                .into_iter()
                .chain([prompt(2), writes(None, "Back."), over(2)]),
        ),
        at_a_pace(
            "a resume while signed out",
            resumes(&[("session/resume", refusal(SIGNED_OUT))]),
        ),
        at_a_pace("a model", {
            let config = |model: &str| {
                json!({"configOptions": [{"id": "model", "currentValue": model, "options":
                    [{"value": "flash"}, {"value": "pro"}]}]})
            };
            let mut opened = config("flash");
            opened["sessionId"] = json!("s");
            let mut chooses = prompt(2);
            chooses["choice"] = json!("pro");
            let mut refused = prompt(3);
            refused["choice"] = json!("flash");
            let mut dies_first = prompt(4);
            dies_first["choice"] = json!("flash");
            [
                json!({"meh": {"id": 1, "method": "session/new", "params": {}}}),
                json!({"agy": {"id": 1, "result": opened}}),
                chooses,
                json!({"agy": {"id": 0, "result": config("pro")},
                    "replies_to": "session/set_config_option"}),
                writes(None, "Hi."),
                over(2),
                refused,
                json!({"agy": {"id": 0, "error": {"code": INTERNAL, "message": "no such model"}},
                    "replies_to": "session/set_config_option"}),
                dies_first,
                dies(),
            ]
        }),
    ];
    for reason in ["refusal", "max_tokens", "max_turn_requests", "newer"] {
        let steps = [prompt(2), writes(None, "Hm."), ends(2, reason)];
        cases.push(case(&format!("ends with {reason}"), steps));
    }
    let layouts = [
        json!({"inputTokens": 100, "outputTokens": 10, "cachedReadTokens": 80, "totalTokens": 110}),
        json!({"inputTokens": 20, "outputTokens": 10, "cachedReadTokens": 80, "thoughtTokens": 5,
            "totalTokens": 115}),
        json!({"inputTokens": 100, "outputTokens": 10, "cachedReadTokens": 40,
            "cachedWriteTokens": 20, "totalTokens": 110}),
        json!({}),
    ];
    let turns = layouts.iter().zip(2..).flat_map(|(usage, id)| {
        let ends = json!({"stopReason": "end_turn", "usage": usage});
        [prompt(id), uses(), reply(id, ends)]
    });
    cases.push(case("usage in several layouts", turns.collect::<Vec<_>>()));
    cases
}

pub fn odd_conversations(seeds: Range<u64>) -> Vec<Case> {
    seeds.map(odd_conversation).collect()
}

fn odd_conversation(seed: u64) -> Case {
    let mut dice = StdRng::seed_from_u64(seed);
    let mut steps = vec![];
    let mut next = 2;
    let mut open: Vec<u64> = vec![];
    let mut request = 90;
    let ids = ["a", "b", "c"];
    for _ in 0..dice.random_range(10..60) {
        let id = *ids.choose(&mut dice).unwrap();
        let text = *["Hm", " ", "\n\nDone.", "and, ", "Next"]
            .choose(&mut dice)
            .unwrap();
        let mut step = match dice.random_range(0..30) {
            0..5 if open.is_empty() => {
                open.push(next);
                next += 1;
                prompt(next - 1)
            }
            0..3 => {
                open.push(next);
                next += 1;
                steer(next - 1)
            }
            3..7 if !open.is_empty() => {
                let its = open.remove(dice.random_range(0..open.len()));
                match dice.random_range(0..12) {
                    0 => ends(its, "cancelled"),
                    1 => refuses(its, INTERNAL, "busy"),
                    2 => ends(its, "refusal"),
                    3 => refuses(its, SIGNED_OUT, "Sign in"),
                    _ => over(its),
                }
            }
            7..12 => writes(
                [None, Some("m"), Some("n")]
                    .choose(&mut dice)
                    .copied()
                    .unwrap(),
                text,
            ),
            12..14 => thinks(text),
            14..18 => runs(id),
            18..21 => ran(id),
            21..24 => uses(),
            24 => schedules(
                "s1",
                ["in_progress", "completed"].choose(&mut dice).unwrap(),
            ),
            25 => cancel(),
            26 => {
                request += 1;
                asks(
                    request,
                    [None, Some(id)].choose(&mut dice).copied().unwrap(),
                    port(),
                )
            }
            27 => answers("8080"),
            28 => json!({"dismisses": true}),
            _ => permission(request + 100, &["allow_once"]),
        };
        let is_update = step["agy"]["method"] == "session/update";
        if is_update && dice.random_bool(0.1) {
            spoil(&mut step["agy"]["params"]["update"], &mut dice);
        }
        step["after_ms"] = json!([1, 10, 500, 3_000].choose(&mut dice).unwrap());
        steps.push(step);
    }
    steps.push(dies());
    Case {
        is_odd: true,
        ..case(&format!("seed {seed}"), steps)
    }
}
