use super::{FILES_SHOWN, Is, Node};
use crate::words;
use meh_link::api::{Index, Listed};
use meh_proto::{
    event::{Awaited, StepKind},
    id::ThreadId,
    thread::{Did, Part},
};

pub fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn doing(did: &Did) -> String {
    if let Some(about) = &did.about {
        return about.clone();
    }
    match did.kind {
        StepKind::Read => format!("Reading {}", name_of(&did.what)),
        StepKind::Edit => format!("Editing {}", name_of(&did.what)),
        StepKind::Search => format!("Searching for {}", did.what),
        StepKind::Run => "Running a command".to_owned(),
        StepKind::Other => did.what.clone(),
    }
}

pub fn names_a_part(part: &Part) -> String {
    let of = |kind: StepKind| part.steps.iter().filter(move |did| did.kind == kind);
    let some = |verb: &str, names: Vec<&str>, what: &str| match (&names[..], part.earlier) {
        ([], _) => None,
        ([name], 0) => Some(format!("{verb} {name}")),
        (_, 0) => Some(format!("{verb} {}", words::count(names.len() as u64, what))),
        _ => Some(format!("{verb} {what}s")),
    };
    let changed = part.files.iter().map(|file| name_of(&file.path));
    let mut read: Vec<_> = of(StepKind::Read).map(|did| name_of(&did.what)).collect();
    read.dedup();
    let about = || {
        of(StepKind::Run)
            .filter_map(|did| did.about.clone())
            .next_back()
    };
    let searched = of(StepKind::Search).map(|did| did.what.as_str());
    some("Changed", changed.collect(), "file")
        .or_else(about)
        .or_else(|| (of(StepKind::Run).count() > 0).then(|| "Ran commands".to_owned()))
        .or_else(|| some("Read", read, "file"))
        .or_else(|| some("Searched for", searched.collect(), "thing"))
        .or_else(|| of(StepKind::Other).map(|did| did.what.clone()).next_back())
        .unwrap_or_default()
}

pub fn did_what(part: &Part, is_over: bool) -> String {
    let changed = match part.files.len() {
        0 => of_kind(part, StepKind::Edit).min(1),
        1..=FILES_SHOWN if !is_over => 0,
        many => many,
    };
    let of = |kind: StepKind| of_kind(part, kind);
    let is_whole = part.earlier == 0;
    let some = |verb: &str, many: usize, what: &str| match many {
        0 => None,
        _ if !is_whole => Some(format!("{verb} {what}s")),
        _ => Some(format!("{verb} {}", words::count(many as u64, what))),
    };
    let all = [
        some("read", of(StepKind::Read), "file"),
        (of(StepKind::Search) > 0).then(|| "searched".to_owned()),
        some("changed", changed, "file"),
        some("ran", of(StepKind::Run), "command"),
        some("used", of(StepKind::Other), "tool"),
    ];
    let all: Vec<_> = all.into_iter().flatten().collect();
    upper(&words::all(&all))
}

fn of_kind(part: &Part, kind: StepKind) -> usize {
    part.steps.iter().filter(|did| did.kind == kind).count()
}

fn upper(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|first| first.to_uppercase());
    first
        .into_iter()
        .flatten()
        .chain(letters)
        .collect::<String>()
}

pub fn waits_for(index: &Index, listed: &Listed) -> Option<String> {
    let is_over = |thread: &ThreadId| {
        let its = index.threads.get(thread);
        its.is_none_or(|its| its.status.is_over())
    };
    let what = listed
        .summary
        .waits
        .iter()
        .find_map(|wait| match &wait.what {
            Awaited::Threads { threads } => {
                let threads = threads.iter().filter(|thread| !is_over(thread));
                let titles = threads.map(|thread| index.threads[thread].summary.title.clone());
                let titles: Vec<_> = titles.collect();
                (!titles.is_empty()).then(|| words::some(&titles, 3))
            }
            Awaited::Checks { .. } => Some("its checks".to_owned()),
            Awaited::Review { .. } => Some("a review".to_owned()),
            Awaited::Build { .. } | Awaited::Time => wait.reason().map(str::to_owned),
            Awaited::Unknown => None,
        });
    what.map(|what| format!("Waits for {what}"))
}

pub fn until(listed: &Listed) -> Option<String> {
    let on = listed.status.goes_on_ms?;
    Some(format!("Until {}", words::clock(on)))
}

pub fn took(node: &Node, now_ms: u64) -> String {
    let span = |to: u64| words::span(to.saturating_sub(node.from_ms));
    match (node.is, node.to_ms) {
        (Is::Plain, _) => words::ago(node.from_ms, now_ms),
        (Is::Going, _) => format!("Running for {}", span(now_ms)),
        (Is::Asks, _) => "Needs you".to_owned(),
        (Is::Waits, _) => "Waiting".to_owned(),
        (_, Some(to)) => format!("Took {}", span(to)),
        (Is::Failed, None) => "Failed".to_owned(),
        (_, None) => String::new(),
    }
}
