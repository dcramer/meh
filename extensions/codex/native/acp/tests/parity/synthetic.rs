use crate::replay::{Case, recordings};
use meh_harness::fuzz_helpers as odd;
use rand::{RngExt, seq::IndexedRandom};
use serde_json::{Value, json};

fn case(name: &str, steps: Vec<Value>) -> Case {
    let open = json!({"meh": {"id": 1, "method": "thread/start", "params": {}}});
    let steps = [open].into_iter().chain(steps);
    let steps = steps.enumerate().map(|(at, mut step)| {
        if step["at_ms"].is_null() {
            step["at_ms"] = json!(at * 10);
        }
        step
    });
    Case {
        name: name.to_owned(),
        on_plan: false,
        steps: steps.collect(),
    }
}

fn on_plan(case: Case) -> Case {
    Case {
        on_plan: true,
        ..case
    }
}

fn says(method: &str, mut params: Value) -> Value {
    if params["threadId"].is_null() {
        params["threadId"] = json!("main");
    }
    json!({"codex": {"method": method, "params": params}})
}

fn sends(id: u64, handover: &str) -> [Value; 2] {
    let input = json!([{"type": "text", "text": "Go"}]);
    let params = json!({"clientUserMessageId": handover, "input": input});
    let reply = json!({"id": id, "result": {"turn": {"id": "t1"}}});
    [
        json!({"meh": {"id": id, "method": "turn/start", "params": params}}),
        json!({"codex": reply}),
    ]
}

fn began() -> Value {
    says("turn/started", json!({"turn": {"id": "t1"}}))
}

fn over(status: &str) -> Value {
    says(
        "turn/completed",
        json!({"turn": {"id": "t1", "status": status}}),
    )
}

fn failed(error: Value) -> Value {
    says(
        "turn/completed",
        json!({"turn": {"id": "t1", "status": "failed", "error": error}}),
    )
}

fn item(item: Value) -> Value {
    says("item/started", json!({"item": item, "turnId": "t1"}))
}

fn done(item: Value) -> Value {
    says("item/completed", json!({"item": item, "turnId": "t1"}))
}

fn in_thread(mut step: Value, thread: &str) -> Value {
    step["codex"]["params"]["threadId"] = json!(thread);
    step
}

fn form(id: Value, properties: Value, required: Value) -> Value {
    let schema = json!({"type": "object", "properties": properties, "required": required});
    let params = json!({"threadId": "main", "turnId": "t1", "serverName": "docs", "mode": "form",
        "message": "Publish?", "requestedSchema": schema});
    json!({"codex": {"id": id, "method": "mcpServer/elicitation/request", "params": params}})
}

fn publish(id: Value) -> Value {
    form(id, json!({"publish": {"type": "boolean"}}), json!([]))
}

fn two_fields(id: Value) -> Value {
    let fields = json!({"a": {"type": "string"}, "b": {"type": "boolean"}});
    form(id, fields, json!([]))
}

fn native(id: &str) -> Value {
    let params = json!({"threadId": "main", "turnId": "t1",
        "questions": [{"id": "why", "question": id}]});
    json!({"codex": {"id": id, "method": "item/tool/requestUserInput", "params": params}})
}

fn answers(text: &str) -> Value {
    json!({"answers": text})
}

fn dismisses() -> Value {
    json!({"dismisses": true})
}

fn resolved(id: Value) -> Value {
    says("serverRequest/resolved", json!({"requestId": id}))
}

fn asks_to_interrupt() -> Value {
    json!({"meh": {"id": 90, "method": "turn/interrupt", "params": {}}})
}

fn interrupted(has_worked: bool) -> Value {
    json!({"codex": match has_worked {
        true => json!({"id": 90, "result": {}}),
        false => json!({"id": 90, "error": {"code": -32000, "message": "busy"}}),
    }})
}

fn limits(primary: u64, secondary: u64, resets: Option<u64>) -> Value {
    let window = |used: u64, minutes: u64| json!({"usedPercent": used, "windowDurationMins": minutes, "resetsAt": resets});
    let limits = json!({"limitId": "codex", "limitName": "Codex",
        "primary": window(primary, 300), "secondary": window(secondary, 10080)});
    json!({"codex": {"method": "account/rateLimits/updated", "params": {"rateLimits": limits}}})
}

fn tokens(thread: &str, total: u64) -> Value {
    let used = |input: u64| {
        json!({"inputTokens": input, "cachedInputTokens": 5, "outputTokens": 3,
            "totalTokens": input + 3})
    };
    let usage = json!({"total": used(total), "last": used(20), "modelContextWindow": 1000});
    says(
        "thread/tokenUsage/updated",
        json!({"threadId": thread, "turnId": "t1", "tokenUsage": usage}),
    )
}

fn in_turn(name: &str, steps: Vec<Value>) -> Case {
    let begins = sends(2, "h-1").into_iter().chain([began()]);
    case(name, begins.chain(steps).collect())
}

fn spawn(id: &str, helper: Option<&str>, status: &str) -> Value {
    let receivers: Vec<_> = helper.into_iter().collect();
    json!({"id": id, "type": "collabAgentToolCall", "tool": "spawnAgent", "status": status,
        "prompt": "Look around", "receiverThreadIds": receivers})
}

fn two_questions(id: &str) -> Value {
    let params = json!({"threadId": "main", "turnId": "t1", "questions": [
        {"id": "a", "question": format!("{id} a")}, {"id": "b", "question": format!("{id} b")}]});
    json!({"codex": {"id": id, "method": "item/tool/requestUserInput", "params": params}})
}

fn command(id: &str, status: &str) -> Value {
    json!({"id": id, "type": "commandExecution", "command": "npm run dev", "cwd": "/work",
        "processId": "7", "status": status})
}

pub fn synthetic() -> Vec<Case> {
    let spent = json!({"message": "Limit", "codexErrorInfo": "usageLimitExceeded"});
    let refused = json!({"message": "Slow down",
        "codexErrorInfo": {"responseTooManyFailedAttempts": {"httpStatusCode": 429}}});
    let later = Some(1_798_690_000);
    let typed = json!({
        "q10": {"type": "string", "title": "Notes"},
        "q3": {"type": "array", "title": "Colors", "items": {"enum": ["red", "blue"]}},
        "q3_other": {"type": "string"},
        "q2": {"type": "integer", "minimum": 2, "title": "Copies"},
        "q1": {"type": "string", "title": "Format", "oneOf": [
            {"const": "pdf", "title": "Document"}, {"const": "html", "title": "Web"}
        ], "default": "html"}
    });
    vec![
        on_plan(in_turn(
            "a_plan_that_is_used_up_says_when_it_goes_on",
            vec![limits(100, 20, later), failed(spent.clone())],
        )),
        on_plan(in_turn(
            "a_plan_with_both_windows_full_waits_for_the_later",
            vec![limits(100, 100, later), failed(spent.clone())],
        )),
        on_plan(in_turn(
            "a_plan_that_doesnt_say_when_it_goes_on_is_tried_again",
            vec![failed(spent.clone())],
        )),
        on_plan(in_turn(
            "a_plan_whose_limit_is_over_is_tried_again",
            vec![limits(100, 20, Some(1)), failed(spent.clone())],
        )),
        on_plan(in_turn(
            "a_plan_that_is_refused_too_often_is_tried_again",
            vec![failed(refused.clone())],
        )),
        in_turn("a_key_that_is_used_up_fails", vec![failed(spent)]),
        in_turn(
            "a_key_that_is_refused_too_often_fails",
            vec![failed(refused)],
        ),
        in_turn(
            "signed_out",
            vec![failed(
                json!({"message": "Sign in", "codexErrorInfo": "unauthorized"}),
            )],
        ),
        in_turn("it_fails_without_saying_why", vec![failed(json!(null))]),
        in_turn(
            "an_error_it_retries",
            vec![
                says(
                    "error",
                    json!({"willRetry": true, "error": {"message": "Reconnecting... 2/5",
                        "codexErrorInfo": "serverOverloaded"}}),
                ),
                says(
                    "error",
                    json!({"willRetry": false, "error": {"message": "No"}}),
                ),
                over("completed"),
            ],
        ),
        in_turn(
            "a_form_of_every_kind",
            vec![
                form(json!(17), typed, json!(["q1", "q2"])),
                answers("Web"),
                answers("1"),
                answers("3"),
                answers("red, green"),
                answers("Skip"),
                resolved(json!(17)),
                over("completed"),
            ],
        ),
        in_turn(
            "an_answer_as_the_turn_fails_with_a_command_left",
            vec![
                item(command("c1", "inProgress")),
                native("open"),
                answers("yes"),
                over("failed"),
            ],
        ),
        in_turn(
            "a_steer_whose_turn_ends_while_it_is_prepared",
            vec![
                json!({"meh": {"id": 3, "method": "turn/steer", "params": {
                    "clientUserMessageId": "h-2", "input": [{"type": "text", "text": "/deploy now"}]}},
                    "holds_skills": true}),
                over("interrupted"),
                json!({"answers_skills": true}),
            ],
        ),
        in_turn(
            "a_form_nobody_can_fill_in",
            vec![
                form(json!("empty"), json!({}), json!([])),
                over("completed"),
            ],
        ),
        case(
            "a_form_outside_a_turn",
            vec![
                publish(json!("early")),
                began(),
                over("completed"),
                publish(json!("late")),
            ],
        ),
        in_turn(
            "questions_and_forms_come_one_after_another",
            vec![
                native("before"),
                two_fields(json!("form")),
                native("after"),
                dismisses(),
                answers("draft"),
                dismisses(),
                answers("ok"),
                item(json!({"id": "u", "type": "userMessage"})),
                resolved(json!("form")),
                over("completed"),
            ],
        ),
        in_turn(
            "a_form_answered_as_the_turn_ends",
            vec![publish(json!(7)), answers("yes"), over("completed")],
        ),
        in_turn(
            "a_form_answered_as_the_turn_fails",
            vec![publish(json!(7)), answers("yes"), over("failed")],
        ),
        in_turn(
            "a_question_answered_as_you_interrupt",
            vec![
                native("open"),
                answers("yes"),
                asks_to_interrupt(),
                interrupted(true),
                over("interrupted"),
            ],
        ),
        in_turn(
            "an_interrupt_that_fails_leaves_its_question",
            vec![
                native("open"),
                asks_to_interrupt(),
                native("during"),
                publish(json!("no")),
                interrupted(false),
                answers("yes"),
                answers("also"),
                publish(json!("new")),
                dismisses(),
                resolved(json!("new")),
                over("completed"),
            ],
        ),
        in_turn(
            "an_interrupt_takes_every_question_back",
            vec![
                two_fields(json!("open")),
                publish(json!("queued")),
                native("last"),
                asks_to_interrupt(),
                native("during"),
                interrupted(true),
                native("late"),
                over("interrupted"),
            ],
        ),
        in_turn(
            "a_form_codex_takes_back",
            vec![
                publish(json!(1)),
                publish(json!(2)),
                resolved(json!(1)),
                answers("no"),
                resolved(json!(2)),
                over("completed"),
            ],
        ),
        in_turn(
            "it_ends_while_it_asks",
            vec![native("open"), json!({"codex_ended": true})],
        ),
        case(
            "it_ends_while_nothing_runs",
            vec![began(), over("completed"), json!({"codex_ended": true})],
        ),
        in_turn(
            "a_helper_spends_tokens_and_starts_another",
            vec![
                item(spawn("s1", None, "inProgress")),
                done(spawn("s1", Some("h1"), "completed")),
                in_thread(began(), "h1"),
                tokens("h1", 100),
                in_thread(item(spawn("s2", None, "inProgress")), "h1"),
                in_thread(done(spawn("s2", Some("h2"), "completed")), "h1"),
                in_thread(began(), "h2"),
                in_thread(item(command("c1", "inProgress")), "h2"),
                tokens("h2", 50),
                tokens("main", 40),
                in_thread(over("completed"), "h2"),
                over("completed"),
                in_thread(over("failed"), "h1"),
            ],
        ),
        in_turn(
            "a_helper_nobody_started",
            vec![
                in_thread(began(), "stranger"),
                in_thread(item(command("c1", "inProgress")), "stranger"),
                tokens("stranger", 30),
                over("completed"),
                in_thread(over("completed"), "stranger"),
            ],
        ),
        in_turn(
            "a_helper_nobody_started_outlives_the_turn",
            vec![
                in_thread(began(), "stranger"),
                over("completed"),
                in_thread(over("completed"), "stranger"),
            ],
        ),
        in_turn(
            "a_helper_that_couldnt_start",
            vec![
                item(spawn("s1", None, "inProgress")),
                done(spawn("s1", None, "failed")),
                over("completed"),
            ],
        ),
        in_turn(
            "a_command_that_cant_be_stopped",
            vec![
                item(command("c1", "inProgress")),
                over("completed"),
                json!({"stops": "c1"}),
                json!({"meh": {"id": 5, "method": "thread/backgroundTerminals/terminate",
                    "params": {}}}),
                json!({"codex": {"id": 5, "result": {"terminated": false}}}),
                json!({"stops": "nobody"}),
            ],
        ),
        in_turn(
            "its_turn_is_over_before_it_says_so",
            vec![
                over("completed"),
                over("completed"),
                began(),
                over("interrupted"),
            ],
        ),
        case(
            "a_turn_that_ends_before_its_reply",
            vec![
                sends(2, "h-1")[0].clone(),
                began(),
                over("completed"),
                sends(2, "h-1")[1].clone(),
            ],
        ),
        case(
            "a_message_it_refuses",
            vec![
                sends(2, "h-1")[0].clone(),
                json!({"codex": {"id": 2, "error": {"code": -32602, "message": "No"}}}),
                sends(3, "h-2")[0].clone(),
                json!({"codex": {"id": 3, "error": {"code": -32000, "message": "Busy"}}}),
            ],
        ),
        in_turn(
            "a_context_that_ran_full",
            vec![
                tokens("main", 40),
                says(
                    "thread/tokenUsage/updated",
                    json!({"tokenUsage": {"total": {"totalTokens": 1000}, "last": {},
                        "modelContextWindow": 1000}}),
                ),
                done(json!({"id": "z", "type": "contextCompaction"})),
                over("completed"),
            ],
        ),
    ]
}

pub fn odd_conversations(seeds: std::ops::Range<u64>) -> Vec<Case> {
    let mut usual = vec![];
    for (at, case) in recordings().into_iter().chain(synthetic()).enumerate() {
        let text = Value::Array(case.steps).to_string();
        let text = text.replace("\"call_", &format!("\"call_{at}_"));
        let text = text.replace("\"msg_", &format!("\"msg_{at}_"));
        let own = ["c1", "s1", "s2"].into_iter();
        let text = own.fold(text, |text, id| {
            text.replace(&format!("\"{id}\""), &format!("\"{id}_{at}\""))
        });
        let thread = text.split("\"thread\":{\"id\":\"").nth(1);
        let thread = thread.and_then(|rest| rest.split('"').next());
        let text = thread.map_or(text.clone(), |thread| text.replace(thread, "main"));
        let turn = text.split("\"turn\":{\"id\":\"").nth(1);
        let turn = turn
            .and_then(|rest| rest.split('"').next())
            .map(str::to_owned);
        let text = turn.map_or(text.clone(), |turn| text.replace(&turn, "t1"));
        let steps: Vec<Value> = serde_json::from_str(&text).unwrap();
        let said = steps.into_iter().map(|mut step| step["codex"].take());
        usual.extend(said.filter(|it| it["method"].is_string() && it["id"].is_null()));
    }
    let of = |seed: u64| {
        let mut dice = odd::dice(seed);
        let mut said = odd::conversation(&usual, &mut dice);
        said.retain(|it| it["method"].is_string() && it["id"].is_null());
        run_one_turn_at_a_time(&mut said);
        let steps = sends(2, "h-1").into_iter();
        let steps = steps.chain([began(), json!({"codex_all": said})]);
        Case {
            on_plan: seed.is_multiple_of(2),
            ..case(&format!("seed {seed}"), steps.collect())
        }
    };
    seeds.map(of).collect()
}

fn run_one_turn_at_a_time(said: &mut Vec<Value>) {
    let (mut turn, mut is_running) = (1, true);
    said.retain_mut(|message| {
        let starts = message["method"] == "turn/started";
        if !starts && message["method"] != "turn/completed" {
            return true;
        }
        if message["params"]["threadId"] != "main" {
            return message["params"]["threadId"].is_string();
        }
        if starts == is_running || !message["params"]["turn"].is_object() {
            return false;
        }
        is_running = starts;
        turn += u32::from(starts);
        message["params"]["turn"]["id"] = json!(format!("t{turn}"));
        true
    });
}

pub fn odd_questions(seeds: std::ops::Range<u64>) -> Vec<Case> {
    let of = |seed: u64| {
        let mut dice = odd::dice(seed ^ 0xa5c);
        let mut steps = sends(2, "h-1").to_vec();
        steps.push(began());
        if dice.random_bool(0.3) {
            steps.push(item(command("c1", "inProgress")));
        }
        let (mut asked, mut is_interrupting) = (0, false);
        for _ in 0..dice.random_range(3..18) {
            let step = match dice.random_range(0..if is_interrupting { 7 } else { 12 }) {
                0 | 1 => {
                    asked += 1;
                    two_fields(json!(asked))
                }
                2 | 3 => {
                    asked += 1;
                    match dice.random_bool(0.3) {
                        true => two_questions(&format!("n{asked}")),
                        false => native(&format!("n{asked}")),
                    }
                }
                4 => resolved(json!(dice.random_range(0..=asked))),
                5 => item(json!({"id": "u", "type": "userMessage"})),
                6 if is_interrupting => {
                    is_interrupting = false;
                    interrupted(dice.random_bool(0.5))
                }
                6 => {
                    is_interrupting = true;
                    asks_to_interrupt()
                }
                7 | 8 => dismisses(),
                _ => answers(
                    ["yes", "no", "Skip", "", "draft"]
                        .choose(&mut dice)
                        .unwrap(),
                ),
            };
            steps.push(step);
        }
        let ends = ["completed", "failed", "interrupted"];
        steps.push(over(ends.choose(&mut dice).unwrap()));
        case(&format!("questions {seed}"), steps)
    };
    seeds.map(of).collect()
}

pub fn an_answer_while_it_is_being_interrupted() -> Case {
    in_turn(
        "an_answer_while_it_is_being_interrupted",
        vec![
            native("first"),
            native("second"),
            asks_to_interrupt(),
            answers("yes"),
            interrupted(true),
            over("interrupted"),
        ],
    )
}

pub fn a_reading_that_doesnt_change() -> Case {
    in_turn(
        "a_reading_that_doesnt_change",
        vec![limits(10, 50, None), limits(20, 50, None)],
    )
}

pub fn two_answers_of_which_it_takes_one() -> Case {
    in_turn(
        "two_answers_of_which_it_takes_one",
        vec![
            publish(json!(1)),
            publish(json!(2)),
            answers("yes"),
            answers("yes"),
            resolved(json!(1)),
            over("failed"),
        ],
    )
}

pub fn a_step_told_twice() -> Case {
    let search = json!({"id": "w", "type": "webSearch", "query": "ACP"});
    in_turn(
        "a_step_told_twice",
        vec![item(search.clone()), item(search)],
    )
}

pub fn an_answer_to_half_a_request() -> Case {
    in_turn(
        "an_answer_to_half_a_request",
        vec![
            native("one"),
            two_questions("two"),
            answers("yes"),
            answers("yes"),
            resolved(json!("one")),
            asks_to_interrupt(),
            interrupted(true),
            over("interrupted"),
        ],
    )
}

pub fn a_choice_of_numbers() -> Case {
    let size = json!({"size": {"type": "integer", "enum": [1, 2]}});
    in_turn(
        "a_choice_of_numbers",
        vec![form(json!(1), size, json!(["size"]))],
    )
}

pub fn a_declined_form_whose_turn_goes_on() -> Case {
    in_turn(
        "a_declined_form_whose_turn_goes_on",
        vec![
            publish(json!(1)),
            dismisses(),
            asks_to_interrupt(),
            interrupted(false),
            over("completed"),
        ],
    )
}

pub fn a_turn_that_ends_twice() -> Case {
    in_turn(
        "a_turn_that_ends_twice",
        vec![over("completed"), over("completed")],
    )
}

pub fn a_number_at(kind: &str, limits: Value, answer: &str) -> Case {
    let mut number = limits;
    number["type"] = json!(kind);
    let steps = vec![
        form(json!(1), json!({"n": number}), json!(["n"])),
        answers(answer),
    ];
    in_turn(&format!("{kind} {answer}"), steps)
}
