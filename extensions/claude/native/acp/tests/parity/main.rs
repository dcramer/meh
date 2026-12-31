mod fuzz;
mod replay;

use meh_harness::{Output, fuzz_helpers as odd};
use meh_proto::event::{EventKind, StepMcpSource};
use replay::{BEGAN_MS, Case, Rest, cases, compare};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

fn lines(outputs: &[Output]) -> Vec<String> {
    let names = std::cell::RefCell::new(BTreeMap::new());
    let line = |output: &Output| {
        let text = format!("{output:?}");
        let mut parts = text.split("MessageId(");
        let mut said = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let (id, rest) = part.split_once(')').unwrap_or((part, ""));
            let mut names = names.borrow_mut();
            let next = names.len() + 1;
            let name = names.entry(id.to_owned()).or_insert(next);
            said.push_str(&format!("message {name}{rest}"));
        }
        said
    };
    outputs.iter().map(line).collect()
}

fn set_known_differences_aside(outputs: &mut Vec<Output>) {
    let has_ended = |output: &mut Output| matches!(output, Output::Event(EventKind::Background { tasks }) if tasks.is_empty());
    let mut listings = outputs.iter().rev();
    let last =
        listings.find(|output| matches!(output, Output::Event(EventKind::Background { .. })));
    let still_runs =
        matches!(last, Some(Output::Event(EventKind::Background { tasks })) if !tasks.is_empty());
    let has_plans = |output: &mut Output| matches!(output, Output::HasNoPlans(_));
    let plans: Vec<_> = outputs.extract_if(.., has_plans).collect();
    let ends: Vec<_> = outputs.extract_if(.., has_ended).collect();
    let mut limits = None;
    outputs.retain_mut(|output| {
        if let Output::Heard { is_saved, .. } = output {
            *is_saved = false;
        }
        let Output::Quota(readings) = output else {
            return true;
        };
        for reading in readings.iter_mut() {
            reading.as_of_ms = 0;
        }
        limits.replace(readings.clone()).as_ref() != Some(readings)
    });
    outputs.extend(plans);
    outputs.extend(ends.into_iter().last().filter(|_| !still_runs));
}

fn set_wake_up_prefixes_aside(outputs: &mut [Output]) {
    for output in outputs {
        if let Output::Event(EventKind::WakeUps { wake_ups }) = output {
            for wake_up in wake_ups {
                wake_up.id = wake_up.id.trim_start_matches("wake-up:").to_owned();
            }
        }
    }
}

fn difference(case: &Case, without: &str) -> Vec<String> {
    let mut compared = compare(case, without);
    set_wake_up_prefixes_aside(&mut compared.after);
    if case.is_odd {
        set_known_differences_aside(&mut compared.before);
        set_known_differences_aside(&mut compared.after);
    }
    let (before, after) = (lines(&compared.before), lines(&compared.after));
    let mut out = vec![];
    let [today, acp] = compared.rests;
    let rests_alike = |today: &Rest, acp: &Rest| {
        let is_early = case.is_odd && acp.can_rest && today.waits_a_moment;
        today.jobs == acp.jobs && (today.can_rest == acp.can_rest || is_early)
    };
    let mut differs = (0..today.len()).filter(|at| !rests_alike(&today[*at], &acp[*at]));
    if let Some(at) = differs.next() {
        out.push(format!("- {:?} after message {at}", today[at]));
        out.push(format!("+ {:?} after message {at}", acp[at]));
    }
    let (mut i, mut j) = (0, 0);
    while i < before.len() || j < after.len() {
        if i < before.len() && j < after.len() && before[i] == after[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let ahead = |all: &[String], from: usize, line: Option<&String>| {
            let mut all = all.iter().skip(from);
            line.and_then(|line| all.position(|it| it == line))
        };
        match (
            ahead(&after, j, before.get(i)),
            ahead(&before, i, after.get(j)),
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
                (i, j) = ((i + 1).min(before.len()), (j + 1).min(after.len()));
            }
        }
    }
    out
}

fn say(differences: &BTreeMap<String, Vec<String>>) -> String {
    let short = |line: &String| line.chars().take(900).collect::<String>();
    let of = |(name, lines): (&String, &Vec<String>)| {
        let lines: Vec<_> = lines.iter().map(short).collect();
        format!("== {name}\n{}\n", lines.join("\n"))
    };
    differences.iter().map(of).collect()
}

fn differences(cases: &[Case], without: &str) -> BTreeMap<String, Vec<String>> {
    let its = cases.iter();
    let its = its.map(|case| (case.name.clone(), difference(case, without)));
    its.filter(|(_, lines)| !lines.is_empty()).collect()
}

#[test]
fn acp_makes_the_same_of_every_case_as_todays_path() {
    let differences = differences(&cases(), "");
    assert!(differences.is_empty(), "{}", say(&differences));
}

#[test]
fn each_extension_is_needed() {
    let cases = cases();
    for without in [
        "tools.meh/wakeUpTime",
        "tools.meh/mcpTool",
        "tools.meh/modelCost",
        "tools.meh/workflow",
        "_tools.meh/response_timing",
        "_tools.meh/response_blocked",
        "_tools.meh/session_replaced",
        "_tools.meh/unsettled_schedule",
        "_tools.meh/watcher",
    ] {
        let differences = differences(&cases, without);
        assert!(!differences.is_empty(), "nothing needs {without}");
    }
}

#[test]
fn todays_path_makes_the_same_of_each_recording() {
    let folder =
        Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests/snapshots");
    for case in cases().into_iter().filter(|case| case.is_recorded) {
        let before = compare(&case, "").before;
        let text = lines(&before).join("\n") + "\n";
        let file = folder.join(format!("{}.txt", case.name));
        if std::env::var_os("UPDATES_SNAPSHOTS").is_some() {
            fs::write(&file, &text).unwrap();
        }
        assert_eq!(text, fs::read_to_string(&file).unwrap(), "{}", case.name);
    }
}

#[test]
fn acp_makes_the_same_of_odd_conversations() {
    let cases: Vec<_> = odd::SEEDS.map(fuzz::case).collect();
    let differences = differences(&cases, "");
    let many = differences.len();
    let some: BTreeMap<_, _> = differences.into_iter().take(8).collect();
    assert!(some.is_empty(), "{many} differ\n{}", say(&some));
}

fn synthetic(steps: Vec<Value>) -> Case {
    Case {
        name: "synthetic".into(),
        is_recorded: false,
        is_odd: false,
        steps,
    }
}

#[test]
fn known_difference_an_unchanged_limit_keeps_the_time_it_was_first_told() {
    let limits = |five_hour: f64, now_ms: u64| {
        let window = |used: f64| json!({"utilization": used, "resetsAt": 1_899_999_999});
        let windows = json!({"five_hour": window(five_hour), "seven_day": window(0.5)});
        let info = json!({"status": "allowed", "unifiedWindows": windows});
        let message = json!({"type": "rate_limit_event", "rate_limit_info": info});
        json!({"message": message, "now_ms": now_ms})
    };
    let case = synthetic(vec![limits(0.1, BEGAN_MS), limits(0.2, BEGAN_MS + 9)]);
    let compared = compare(&case, "");
    let times = |outputs: &[Output]| {
        let Some(Output::Quota(readings)) = outputs.last() else {
            panic!("it told no limits")
        };
        let times = readings
            .iter()
            .map(|it| (it.window.clone(), it.as_of_ms - BEGAN_MS));
        times.collect::<BTreeMap<_, _>>()
    };
    let of = |hours, week| BTreeMap::from([("5-hour".into(), hours), ("week".into(), week)]);
    assert_eq!(times(&compared.before), of(9, 9));
    assert_eq!(times(&compared.after), of(9, 0));
}

#[test]
fn known_difference_work_that_ended_is_told_with_the_turn_that_comes_and_goes_at_once() {
    let tasks = |tasks: Value| {
        json!({"message": {"type": "system",
        "subtype": "background_tasks_changed", "tasks": tasks}, "now_ms": BEGAN_MS})
    };
    let case = synthetic(vec![
        tasks(json!([{"task_id": "b1", "description": "Test"}])),
        tasks(json!([])),
        json!({"message": {"type": "result", "subtype": "success"}, "now_ms": BEGAN_MS}),
    ]);
    let compared = compare(&case, "");
    let has_ended = |outputs: &[Output]| {
        let ended = |it: &Output| matches!(it, Output::Event(EventKind::Background { tasks }) if tasks.is_empty());
        outputs.iter().any(ended)
    };
    assert!(!has_ended(&compared.before) && has_ended(&compared.after));
    let can_rest = compared.rests.map(|its| its.last().unwrap().can_rest);
    assert_eq!(can_rest, [false, true]);
}

#[test]
fn known_difference_what_was_planned_on_disk_is_told_as_soon_as_a_turn_begins() {
    let planned = json!([{"id": "c1", "prompt": "Look again", "on_disk": true}]);
    let case = synthetic(vec![
        json!({"handed": "h-1"}),
        json!({"on_disk": planned}),
        json!({"begin_after": 0}),
        json!({"message": {"type": "user", "uuid": "h-1", "isReplay": true}, "now_ms": BEGAN_MS}),
    ]);
    let compared = compare(&case, "");
    let plans_come_before_its_heard = |outputs: &[Output]| {
        let at = |is: fn(&Output) -> bool| outputs.iter().position(is).unwrap();
        at(|it| matches!(it, Output::HasNoPlans(false)))
            < at(|it| matches!(it, Output::Heard { .. }))
    };
    assert!(!plans_come_before_its_heard(&compared.before));
    assert!(plans_come_before_its_heard(&compared.after));
}

#[test]
fn known_difference_the_name_of_an_mcp_server_may_have_two_underscores() {
    let mut cases = cases();
    cases.retain(|case| case.name == "mcp");
    let text = Value::Array(std::mem::take(&mut cases[0].steps)).to_string();
    let text = text.replace("mcp__linear__", "mcp__my__linear__");
    let text = text.replace("\"linear\"", "\"my__linear\"");
    cases[0].steps = serde_json::from_str(&text).unwrap();
    let compared = compare(&cases[0], "");
    let servers = |outputs: &[Output]| {
        let server = |it: &Output| match it {
            Output::Event(EventKind::Step(step)) => match &step.mcp.as_ref()?.source {
                StepMcpSource::Server { name } if name != "meh" => {
                    Some((name.clone(), step.subject.starts_with("my__linear.")))
                }
                _ => None,
            },
            _ => None,
        };
        outputs
            .iter()
            .filter_map(server)
            .collect::<BTreeMap<_, _>>()
    };
    let of = |name: &str, is_right| BTreeMap::from([(name.to_owned(), is_right)]);
    assert_eq!(servers(&compared.before), of("my", false));
    assert_eq!(servers(&compared.after), of("my__linear", true));
}
