mod fuzz;
mod replay;

use meh_harness::{Output, fuzz_helpers as odd};
use meh_proto::event::{EventKind, Live};
use replay::{Case, cases, compare};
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
    let has_plans = |output: &mut Output| matches!(output, Output::HasNoPlans(_));
    let has_ended = |output: &mut Output| matches!(output, Output::Event(EventKind::Background { tasks }) if tasks.is_empty());
    let mut listings = outputs.iter().rev();
    let last =
        listings.find(|output| matches!(output, Output::Event(EventKind::Background { .. })));
    let still_runs =
        matches!(last, Some(Output::Event(EventKind::Background { tasks })) if !tasks.is_empty());
    let plans: Vec<_> = outputs.extract_if(.., has_plans).collect();
    let ends: Vec<_> = outputs.extract_if(.., has_ended).collect();
    let mut limits = None;
    let mut workflow = None;
    outputs.retain_mut(|output| {
        if let Output::Heard { is_saved, .. } = output {
            *is_saved = false;
        }
        if let Output::Live(Live::Workflow { .. }) = output {
            return workflow.replace(output.clone()).as_ref() != Some(output);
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
    let is_known = |at: usize| case.is_odd && acp[at];
    let mut differs = (0..today.len()).filter(|at| today[*at] != acp[*at]);
    if let Some(at) = differs.find(|at| !is_known(*at)) {
        out.push(format!("- can_rest: {} after message {at}", today[at]));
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
