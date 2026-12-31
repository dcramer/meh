mod replay;
mod synthetic;

use meh_harness::{Output, fuzz_helpers as odd};
use meh_proto::event::{EventKind, Live, Step};
use replay::{By, Case, Played, play, recordings};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    fs, iter,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};
use synthetic::{
    a_choice_of_numbers, a_declined_form_whose_turn_goes_on, a_number_at,
    a_reading_that_doesnt_change, a_step_told_twice, a_turn_that_ends_twice,
    an_answer_to_half_a_request, an_answer_while_it_is_being_interrupted, odd_conversations,
    odd_questions, synthetic, two_answers_of_which_it_takes_one,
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

fn settles_a_question(output: &Output, asked: &HashSet<String>) -> bool {
    handover_of(output).is_some_and(|handover| asked.contains(&handover))
}

fn handover_of(output: &Output) -> Option<String> {
    match output {
        Output::Heard { handover, .. } | Output::Dropped(handover) => Some(handover.clone()),
        _ => None,
    }
}

fn settle_questions_with_their_turn(outputs: &mut Vec<Output>) {
    let ids = outputs.iter().filter_map(|output| match output {
        Output::Event(EventKind::Asked { id, .. })
        | Output::FormQuestion(EventKind::Asked { id, .. }) => Some(id.to_string()),
        _ => None,
    });
    let asked: HashSet<_> = ids.collect();
    let mut settled = vec![];
    for output in std::mem::take(outputs) {
        if settles_a_question(&output, &asked) {
            settled.push(output);
            continue;
        }
        if matches!(output, Output::Event(EventKind::TurnFinished { .. })) {
            settled.sort_by_key(handover_of);
            outputs.append(&mut settled);
        }
        outputs.push(output);
    }
    settled.sort_by_key(handover_of);
    outputs.append(&mut settled);
}

fn set_answers_heard_in_part_aside(before: &mut [String], after: &[String]) {
    let asked = after.iter();
    let forms = asked.filter_map(|line| line.strip_prefix("FormQuestion(Asked { id: "));
    let forms: Vec<_> = forms.filter_map(|line| line.split(',').next()).collect();
    for line in before {
        let dropped = line.strip_prefix("Dropped(\"");
        let id = dropped.and_then(|it| it.strip_suffix("\")"));
        let heard = id.map(|id| format!("Heard {{ handover: \"{id}\", is_saved: true }}"));
        if let Some(heard) = heard.filter(|it| after.contains(it) && forms.contains(&id.unwrap())) {
            *line = heard;
        }
        let heard = line.strip_prefix("Heard { handover: ");
        let id = heard.and_then(|it| it.strip_suffix(", is_saved: true }"));
        let dropped = id.map(|id| format!("Dropped({id})"));
        if let Some(dropped) = dropped.filter(|it| after.contains(it)) {
            *line = dropped;
        }
    }
}

fn leave_out_what_recordings_cover(lines: &mut Vec<String>) {
    let mut steps = HashMap::new();
    lines.retain(|line| {
        let Some((id, _)) = line.split_once("\", kind: ") else {
            return !line.starts_with("Live(Thinking");
        };
        steps.insert(id.to_owned(), line.clone()).as_ref() != Some(line)
    });
    for line in lines {
        if let Some((start, rest)) = line.split_once('#') {
            let rest = rest.trim_start_matches(|it: char| it.is_ascii_digit());
            *line = format!("{start}#{rest}");
        }
    }
}

fn leave_out_turns_that_never_ran(outputs: &mut Vec<Output>) {
    let mut is_running = false;
    outputs.retain(|output| match output {
        Output::Event(EventKind::TurnStarted) => !std::mem::replace(&mut is_running, true),
        Output::Event(EventKind::TurnFinished { .. }) => std::mem::take(&mut is_running),
        Output::Event(EventKind::Paused { .. }) | Output::SignedOut => is_running,
        _ => true,
    });
}

fn set_known_differences_aside(outputs: &mut Vec<Output>) {
    settle_questions_with_their_turn(outputs);
    leave_out_turns_that_never_ran(outputs);
    for output in outputs {
        match output {
            Output::Quota(readings) => readings.iter_mut().for_each(|it| it.as_of_ms = 0),
            Output::Live(Live::Background { last_output_ms, .. }) => {
                *last_output_ms = last_output_ms.map(|_| 0);
            }
            Output::Event(EventKind::Step(Step { subject, tool, .. }))
                if tool.as_ref() == Some(subject) =>
            {
                *tool = None;
            }
            _ => {}
        }
    }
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
    all.extend(
        played
            .sent
            .iter()
            .map(|sent| format!("sends {}", sorted(sent))),
    );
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

fn differences(cases: &[Case], without: &'static str) -> BTreeMap<String, Vec<String>> {
    let compare = |case: &Case| {
        let (mut before, mut after) = (plays(case, By::Today), plays(case, By::Acp { without }));
        set_known_differences_aside(&mut before.outputs);
        set_known_differences_aside(&mut after.outputs);
        let (mut before, mut after) = (told(&before), told(&after));
        if case.name.starts_with("questions ") {
            set_answers_heard_in_part_aside(&mut before, &after);
        }
        if case.name.starts_with("seed ") {
            leave_out_what_recordings_cover(&mut before);
            leave_out_what_recordings_cover(&mut after);
        }
        (case.name.clone(), differing(&before, &after))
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
        workers
            .into_iter()
            .flat_map(|it| it.join().unwrap())
            .collect()
    })
}

fn say(differences: &BTreeMap<String, Vec<String>>) -> String {
    let short = |line: &String| line.chars().take(700).collect::<String>();
    let of = |(name, lines): (&String, &Vec<String>)| {
        let lines: Vec<_> = lines.iter().map(short).collect();
        format!("== {name}\n{}\n", lines.join("\n"))
    };
    differences.iter().map(of).collect()
}

#[test]
fn acp_makes_the_same_of_every_case_as_todays_path() {
    let mut cases = recordings();
    cases.extend(synthetic());
    let differences = differences(&cases, "");
    assert!(differences.is_empty(), "{}", say(&differences));
}

#[test]
fn acp_makes_the_same_of_odd_conversations() {
    let mut cases = odd_conversations(odd::SEEDS);
    cases.extend(odd_questions(0..300));
    let differences = differences(&cases, "");
    let many = differences.len();
    let some: BTreeMap<_, _> = differences.into_iter().take(8).collect();
    assert!(some.is_empty(), "{many} differ\n{}", say(&some));
}

const EXTENSIONS: [&str; 6] = [
    "_tools.meh/response_timing",
    "_tools.meh/response_blocked",
    "_tools.meh/watcher",
    "tools.meh/agentQuestion",
    "tools.meh/leftRunning",
    "tools.meh/mcpTool",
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

fn both(case: &Case) -> [Played; 2] {
    [plays(case, By::Today), plays(case, By::Acp { without: "" })]
}

#[test]
fn known_difference_a_question_waits_until_an_interrupt_is_settled() {
    let asked = |played: &Played| {
        let is_question = |it: &&Output| matches!(it, Output::Event(EventKind::Asked { .. }));
        played.outputs.iter().filter(is_question).count()
    };
    let played = both(&an_answer_while_it_is_being_interrupted());
    assert_eq!(played.each_ref().map(asked), [2, 1]);
}

#[test]
fn known_difference_an_unchanged_limit_keeps_the_time_it_was_first_told() {
    let times = |played: &Played| {
        let is_quota = |it: &Output| match it {
            Output::Quota(readings) => Some(readings.iter().map(|it| it.as_of_ms).collect()),
            _ => None,
        };
        let times: Vec<u64> = played.outputs.iter().rev().find_map(is_quota).unwrap();
        times.iter().max().unwrap() - times.iter().min().unwrap()
    };
    let played = both(&a_reading_that_doesnt_change());
    assert_eq!(played.each_ref().map(times), [0, 10]);
}

#[test]
fn the_name_of_an_mcp_server_may_have_two_underscores() {
    let steps = |played: &Played| {
        let step = |it: &Output| match it {
            Output::Event(EventKind::Step(step)) => Some((step.subject.clone(), step.mcp.clone())),
            _ => None,
        };
        played.outputs.iter().filter_map(step).collect::<Vec<_>>()
    };
    let mut cases = recordings();
    cases.retain(|case| case.name == "mcp");
    let text = Value::Array(std::mem::take(&mut cases[0].steps)).to_string();
    let text = text.replace("\"linear\"", "\"my__linear\"");
    cases[0].steps = serde_json::from_str(&text).unwrap();
    let [before, after] = both(&cases[0]).each_ref().map(steps);
    assert!(
        before
            .iter()
            .any(|(subject, _)| subject == "my__linear.find")
    );
    assert_eq!(before, after);
}

fn settled(played: &Played) -> Vec<bool> {
    let is_heard = |it: &Output| match it {
        Output::Heard { is_saved, .. } => Some(*is_saved),
        Output::Dropped(handover) if handover != "h-1" => Some(false),
        _ => None,
    };
    played.outputs.iter().filter_map(is_heard).collect()
}

#[test]
fn known_difference_answers_are_heard_together() {
    let played = both(&two_answers_of_which_it_takes_one());
    let [before, after] = played.each_ref().map(settled);
    assert_eq!((before, after), (vec![true, false], vec![false, false]));
    let played = both(&an_answer_to_half_a_request());
    let [before, after] = played.each_ref().map(settled);
    assert_eq!((before, after), (vec![true, false], vec![false, false]));
}

#[test]
fn known_difference_a_form_you_declined_isnt_said_again() {
    let played = both(&a_declined_form_whose_turn_goes_on());
    assert_eq!(played.each_ref().map(settled), [vec![false], vec![true]]);
}

#[test]
fn known_difference_a_turn_that_ends_twice_is_told_once() {
    let ends = |played: &Played| {
        let is_end = |it: &&Output| matches!(it, Output::Event(EventKind::TurnFinished { .. }));
        played.outputs.iter().filter(is_end).count()
    };
    let played = both(&a_turn_that_ends_twice());
    assert_eq!(played.each_ref().map(ends), [2, 1]);
}

#[test]
fn a_number_out_of_bounds_is_asked_again() {
    let limits = json!({"minimum": 1.0, "maximum": 3.0});
    let around = json!({"exclusiveMinimum": 0, "exclusiveMaximum": 4});
    let sent = |played: &Played| played.sent.iter().any(|sent| sent["result"].is_object());
    for kind in ["integer", "number"] {
        for limits in [&limits, &around] {
            for (answer, is_sent) in [("99", false), ("-5", false), ("2", true), ("3", true)] {
                let played = both(&a_number_at(kind, limits.clone(), answer));
                assert_eq!(
                    played.each_ref().map(sent),
                    [is_sent; 2],
                    "{kind} {limits} {answer}"
                );
            }
        }
    }
    let played = both(&a_number_at("integer", around, "4"));
    assert_eq!(played.each_ref().map(sent), [false; 2]);
}

#[test]
fn known_difference_a_fraction_may_be_the_limit_itself() {
    let sent = |played: &Played| played.sent.iter().any(|sent| sent["result"].is_object());
    let played = both(&a_number_at("number", json!({"exclusiveMinimum": 0}), "0"));
    assert_eq!(played.each_ref().map(sent), [false, true]);
}

#[test]
fn known_difference_a_choice_of_numbers_has_no_choices() {
    let choices = |played: &Played| {
        let choices = |it: &Output| match it {
            Output::FormQuestion(EventKind::Asked { choices, .. }) => Some(choices.len()),
            _ => None,
        };
        played.outputs.iter().find_map(choices)
    };
    let played = both(&a_choice_of_numbers());
    assert_eq!(played.each_ref().map(choices), [Some(2), Some(0)]);
}

#[test]
fn known_difference_a_step_that_doesnt_change_is_told_once() {
    let steps = |played: &Played| {
        let is_step = |it: &&Output| matches!(it, Output::Event(EventKind::Step(_)));
        played.outputs.iter().filter(is_step).count()
    };
    let played = both(&a_step_told_twice());
    assert_eq!(played.each_ref().map(steps), [2, 1]);
}

#[test]
fn known_difference_a_command_last_wrote_when_it_was_read() {
    let times = |played: &Played| {
        let time = |it: &Output| match it {
            Output::Live(Live::Background { last_output_ms, .. }) => *last_output_ms,
            _ => None,
        };
        played.outputs.iter().filter_map(time).collect::<Vec<_>>()
    };
    let mut cases = recordings();
    cases.retain(|case| case.name == "background_terminal");
    let [before, after] = both(&cases[0]).each_ref().map(times);
    assert_eq!(before.len(), after.len());
    let late = after
        .iter()
        .zip(&before)
        .map(|(after, before)| after - before);
    let late: Vec<_> = late.collect();
    assert!(
        late.iter().any(|ms| *ms > 0) && late.iter().all(|ms| *ms <= 2_000),
        "{late:?}"
    );
}
