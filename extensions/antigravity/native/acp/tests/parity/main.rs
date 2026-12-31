mod replay;
mod synthetic;

use meh_harness::{Output, fuzz_helpers::SEEDS};
use meh_proto::event::{EventKind, Live};
use replay::{By, Case, Played, play, recordings};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs, iter,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};
use synthetic::{
    a_choice_of_numbers, a_steer_it_cant_give_back_while_it_switches_models,
    a_stop_while_it_switches_models, odd_conversations, synthetic,
};

fn lines(outputs: &[Output]) -> Vec<String> {
    let names = RefCell::new(HashMap::new());
    let named = |text: String, kind: &str| {
        let mut parts = text.split(kind);
        let mut said = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let (id, rest) = part.split_once(')').unwrap_or((part, ""));
            let mut names = names.borrow_mut();
            let next = names.len() + 1;
            let name = names.entry(id.to_owned()).or_insert(next);
            said.push_str(&format!("#{name}{rest}"));
        }
        said
    };
    let line = |output: &Output| {
        let text = named(named(format!("{output:?}"), "MessageId("), "QuestionId(");
        match output {
            Output::Heard { handover, .. } | Output::Dropped(handover) => {
                match names.borrow().get(handover) {
                    Some(name) => text.replace(handover, &format!("#{name}")),
                    None => text,
                }
            }
            _ => text,
        }
    };
    outputs.iter().map(line).collect()
}

#[test]
fn todays_path_makes_the_same_of_each_recording() {
    let folder =
        Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests/snapshots");
    each(&recordings(), |case| {
        let played = plays(case, By::Today);
        let mut text = lines(&played.outputs).join("\n");
        text.push_str("\n\n");
        text.push_str(&played.results.join("\n"));
        text.push('\n');
        let file = folder.join(format!("{}.txt", case.name));
        if std::env::var_os("UPDATES_SNAPSHOTS").is_some() {
            fs::write(&file, &text).unwrap();
        }
        assert_eq!(text, fs::read_to_string(&file).unwrap(), "{}", case.name);
    });
}

fn differing(before: &[String], after: &[String]) -> Vec<String> {
    let (mut out, mut i, mut j) = (vec![], 0, 0);
    let ahead = |all: &[String], from: usize, line: Option<&String>| {
        line.and_then(|line| all.iter().skip(from).position(|it| it == line))
    };
    while i < before.len() || j < after.len() {
        if i < before.len() && before.get(i) == after.get(j) {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        match (
            ahead(after, j, before.get(i)),
            ahead(before, i, after.get(j)),
        ) {
            (Some(by), other) if other.is_none_or(|other| by <= other) => {
                out.extend(after[j..j + by].iter().map(|line| format!("+ {line}")));
                j += by;
            }
            (_, Some(by)) => {
                out.extend(before[i..i + by].iter().map(|line| format!("- {line}")));
                i += by;
            }
            _ => {
                out.extend(before.get(i).map(|line| format!("- {line}")));
                out.extend(after.get(j).map(|line| format!("+ {line}")));
                (i, j) = (i + 1, j + 1);
            }
        }
    }
    out
}

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(name, _)| *name);
            let fields = fields.into_iter();
            Value::Object(fields.map(|(k, v)| (k.clone(), sorted(v))).collect())
        }
        Value::Array(items) => items.iter().map(sorted).collect(),
        _ => value.clone(),
    }
}

fn told(played: &Played) -> Vec<String> {
    let mut all = lines(&played.outputs);
    let sent = played.sent.iter();
    all.extend(sent.map(|sent| format!("sends {}", sorted(sent))));
    all.extend(played.results.iter().cloned());
    let rests = played.rests.iter().enumerate();
    all.extend(rests.map(|(at, can_rest)| format!("can rest after step {at}: {can_rest}")));
    all
}

fn plays(case: &Case, by: By) -> Played {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build();
    let mut played = runtime.unwrap().block_on(play(case, by));
    for output in &mut played.outputs {
        if let Output::TurnFinished { end, usage, .. } = output {
            let finished = EventKind::turn_finished(end.clone(), (**usage).clone());
            *output = Output::Event(finished);
        }
    }
    played
}

fn drop_after_the_turn(outputs: &mut [Output]) {
    let mut at = 0;
    while at < outputs.len() {
        if matches!(
            outputs[at],
            Output::Event(EventKind::Paused { .. }) | Output::SignedOut
        ) && let Some(Output::Dropped(_)) = outputs.get(at + 1)
            && let Some(Output::Event(EventKind::TurnFinished { .. })) = outputs.get(at + 2)
        {
            outputs.swap(at + 1, at + 2);
        }
        at += 1;
    }
}

fn set_known_differences_aside(outputs: &mut Vec<Output>) {
    drop_after_the_turn(outputs);
    outputs.retain(|output| !matches!(output, Output::Event(EventKind::QuestionWithdrawn { .. })));
    let mut following = outputs.clone().into_iter().skip(1);
    outputs.retain(|output| {
        let next = following.next();
        let is_summarized = matches!(
            next,
            Some(Output::Live(Live::Thinking { summary: Some(_) }))
        );
        !is_summarized || !matches!(output, Output::Live(Live::Thinking { summary: None }))
    });
}

fn is_stopped(case: &Case) -> bool {
    let mut steps = case.steps.iter();
    steps.any(|step| step["meh"]["method"] == "session/cancel")
}

fn drop_answers_last(outputs: &mut Vec<Output>) {
    let is_dropped_answer =
        |output: &mut Output| matches!(output, Output::Dropped(its) if !its.starts_with("h-"));
    let mut dropped: Vec<_> = outputs.extract_if(.., is_dropped_answer).collect();
    dropped.sort_by_key(|output| format!("{output:?}"));
    outputs.append(&mut dropped);
}

fn settle_before_the_pause(outputs: &mut [Output]) {
    let is_pause = |output: &Output| {
        matches!(
            output,
            Output::Event(EventKind::Paused { .. }) | Output::SignedOut
        )
    };
    let is_settled = |output: &Output| match output {
        Output::Heard { .. } => true,
        Output::Dropped(its) => !its.starts_with("h-"),
        _ => false,
    };
    for at in 1..outputs.len() {
        if is_settled(&outputs[at]) && is_pause(&outputs[at - 1]) {
            outputs.swap(at - 1, at);
        }
    }
    let is_heard = |output: &Output| matches!(output, Output::Heard { .. });
    for heard in outputs.chunk_by_mut(|one, next| is_heard(one) && is_heard(next)) {
        heard.sort_by_key(|output| format!("{output:?}"));
    }
}

fn differences(cases: &[Case], without: &'static str) -> BTreeMap<String, Vec<String>> {
    let compare = |case: &Case| {
        let mut played = [By::Today, By::Acp { without }].map(|by| plays(case, by));
        for its in &mut played {
            if is_stopped(case) {
                drop_answers_last(&mut its.outputs);
            }
            if case.is_odd {
                settle_before_the_pause(&mut its.outputs);
            }
            set_known_differences_aside(&mut its.outputs);
        }
        let [before, after] = played;
        (case.name.clone(), differing(&told(&before), &told(&after)))
    };
    let all = each(cases, compare);
    all.into_iter().filter(|(_, its)| !its.is_empty()).collect()
}

fn each<T: Send>(cases: &[Case], does: impl Fn(&Case) -> T + Sync) -> Vec<T> {
    let taken = AtomicUsize::new(0);
    let works = || {
        let next = || cases.get(taken.fetch_add(1, Ordering::Relaxed));
        iter::from_fn(next).map(&does).collect::<Vec<_>>()
    };
    thread::scope(|scope| {
        let workers: Vec<_> = (0..4).map(|_| scope.spawn(works)).collect();
        let done = workers.into_iter().flat_map(|it| it.join().unwrap());
        done.collect()
    })
}

fn say(differences: &BTreeMap<String, Vec<String>>) -> String {
    let short = |line: &String| line.chars().take(400).collect::<String>();
    let of = |(name, lines): (&String, &Vec<String>)| {
        let lines: Vec<_> = lines.iter().map(short).collect();
        format!("== {name}\n{}\n", lines.join("\n"))
    };
    differences.iter().map(of).collect()
}

#[test]
fn the_bridge_makes_the_same_of_every_case_as_todays_path() {
    let mut cases = recordings();
    cases.extend(synthetic());
    let differences = differences(&cases, "");
    assert!(differences.is_empty(), "{}", say(&differences));
}

#[test]
fn the_bridge_makes_the_same_of_odd_conversations() {
    let differences = differences(&odd_conversations(SEEDS), "");
    let many = differences.len();
    let some: BTreeMap<_, _> = differences.into_iter().take(8).collect();
    assert!(some.is_empty(), "{many} differ\n{}", say(&some));
}

const EXTENSIONS: [&str; 5] = [
    "_tools.meh/answer_settled",
    "tools.meh/inferredReceipt",
    "tools.meh/mcpTool",
    "_tools.meh/response_timing",
    "_tools.meh/response_blocked",
];

#[test]
fn each_extension_is_needed() {
    let mut cases = recordings();
    cases.extend(synthetic());
    for without in EXTENSIONS {
        let differences = differences(&cases, without);
        assert!(!differences.is_empty(), "nothing needs {without}");
    }
}

fn named(name: &str) -> Case {
    let mut cases = recordings().into_iter().chain(synthetic());
    cases.find(|case| case.name == name).unwrap()
}

fn at(played: &Played, is: impl Fn(&Output) -> bool) -> Vec<usize> {
    let outputs = played.outputs.iter().enumerate();
    outputs.filter(|(_, it)| is(it)).map(|(at, _)| at).collect()
}

fn both(case: &Case) -> [Played; 2] {
    [By::Today, By::Acp { without: "" }].map(|by| plays(case, by))
}

#[test]
fn known_difference_an_answer_it_never_took_comes_back_at_the_stop() {
    let is_dropped = |it: &Output| matches!(it, Output::Dropped(_));
    let is_text = |it: &Output| matches!(it, Output::Live(Live::Text { .. }));
    let is_before_the_text =
        both(&named("a stop after it took one of two answers")).map(|played| {
            let last = *at(&played, is_text).last().unwrap();
            at(&played, is_dropped)[0] < last
        });
    assert_eq!(is_before_the_text, [false, true]);
}

#[test]
fn known_difference_a_question_is_withdrawn_as_its_turn_ends() {
    let is_withdrawn =
        |it: &Output| matches!(it, Output::Event(EventKind::QuestionWithdrawn { .. }));
    let many = both(&named("an open question as the turn ends"));
    let many = many.map(|played| at(&played, is_withdrawn).len());
    assert_eq!(many, [0, 1]);
}

#[test]
fn known_difference_a_message_comes_back_after_the_turn_it_paused() {
    let is_end = |it: &Output| matches!(it, Output::Event(EventKind::TurnFinished { .. }));
    let is_pause = |it: &Output| {
        matches!(
            it,
            Output::Event(EventKind::Paused { .. }) | Output::SignedOut
        )
    };
    for name in ["a limit at once", "signed out"] {
        let order = both(&named(name)).map(|played| {
            let dropped = at(&played, |it| matches!(it, Output::Dropped(_)))[0];
            (
                at(&played, is_pause)[0] < dropped,
                at(&played, is_end)[0] < dropped,
            )
        });
        assert_eq!(order, [(true, false), (true, true)], "{name}");
    }
}

#[test]
fn known_difference_thinking_shows_before_its_first_summary() {
    let is_empty = |it: &Output| matches!(it, Output::Live(Live::Thinking { summary: None }));
    let many = both(&named("text_and_reasoning")).map(|played| at(&played, is_empty).len());
    assert_eq!(many, [0, 1]);
}

#[test]
fn known_difference_a_choice_of_numbers_has_no_buttons() {
    let choices = both(&a_choice_of_numbers()).map(|played| {
        let asked = played.outputs.into_iter().find_map(|it| match it {
            Output::FormQuestion(EventKind::Asked { choices, .. }) => Some(choices.len()),
            _ => None,
        });
        asked.unwrap()
    });
    assert_eq!(choices, [2, 0]);
}

fn prompts(played: &Played) -> usize {
    let sent = played.sent.iter();
    sent.filter(|it| it["method"] == "session/prompt").count()
}

#[test]
fn known_difference_a_stop_while_it_switches_models_holds_the_message() {
    let both = both(&a_stop_while_it_switches_models());
    assert_eq!(both.each_ref().map(prompts), [1, 0]);
    let results = both.map(|played| played.results);
    let refused = r#"session/cancel : Err("nothing is running")"#;
    assert_eq!(results[0], ["session/prompt h-2: Ok(())", refused]);
    let stopped = "session/prompt h-2: Err(Stopped)";
    assert_eq!(results[1], [stopped, "session/cancel : Ok(())"]);
}

#[test]
fn a_steer_it_cant_give_back_still_goes() {
    let case = a_steer_it_cant_give_back_while_it_switches_models();
    let played = plays(&case, By::Acp { without: "" });
    assert_eq!(prompts(&played), 2, "{:?}", played.results);
    assert!(played.read.iter().any(|(_, its)| its == "h-3"));
}

#[test]
fn a_steer_is_heard_once_the_model_has_it() {
    const AT_MOST_MS: u64 = 5;
    let mut many = 0;
    for case in recordings() {
        let steers = case.steps.iter().filter(|step| step["steers"] == true);
        for steer in steers {
            many += 1;
            let handover = steer["handover"].as_str().unwrap();
            let had = case.steps.iter().find(|step| step["model_has"] == handover);
            let had_ms = had.map(|step| step["at_ms"].as_u64().unwrap());
            for played in both(&case) {
                let heard = played.read.iter().find(|(_, its)| its == handover);
                let is_right = match (had_ms, heard) {
                    (Some(had_ms), Some((heard_ms, _))) => {
                        (had_ms..=had_ms + AT_MOST_MS).contains(heard_ms)
                    }
                    (None, None) => true,
                    _ => false,
                };
                assert!(is_right, "{} {handover}: {had_ms:?} {heard:?}", case.name);
            }
        }
    }
    assert!(many >= 9);
}
