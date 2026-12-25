use meh_link::api::{
    Index, Listed,
    worked::{
        Details, DidSome, Doing, HelperDetails, PartDetails, PartIs, PlanSoFar, PullRequestOfWork,
        Question, WaitsFor, Work, Worked, WorkedHelper, WorkedPart,
    },
};
use meh_proto::{
    event::{Awaited, PlanItem, PlanStatus, StepKind},
    id::ThreadId,
    thread::{Did, Does, Helper, Needs, Part, Span, State, Summary, Trail, Went},
};
use serde::Serialize;
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    sync::Arc,
};

const LONGEST_TITLE: usize = 200;
const LONGEST_QUESTION: usize = 400;
const LONGEST_CHOICE: usize = 100;
const MOST_CHOICES: usize = 9;
const MOST_WAITS: usize = 5;
const MOST_PLANNED: usize = 100;
const KINDS: [StepKind; 5] = [
    StepKind::Read,
    StepKind::Search,
    StepKind::Edit,
    StepKind::Run,
    StepKind::Other,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shows {
    pub thread: ThreadId,
    pub below: Option<ThreadId>,
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_owned(),
    }
}

fn size(of: &impl Serialize) -> usize {
    serde_json::to_vec(of).map_or(usize::MAX / 2, |its| its.len() + 1)
}

fn goes_on(listed: &Listed) -> bool {
    matches!(
        listed.status.is,
        State::Working | State::NeedsYou | State::Later
    )
}

fn known(index: &Index, shows: &[Shows]) -> BTreeMap<ThreadId, Option<ThreadId>> {
    let mut all = BTreeMap::new();
    for its in shows
        .iter()
        .filter(|its| index.threads.contains_key(&its.thread))
    {
        all.entry(its.thread).or_insert(its.below);
    }
    let above = |thread: ThreadId| all.get(&thread).copied().flatten();
    let is_there = |thread: &ThreadId| all.contains_key(thread);
    let most = all.len();
    let ends = |from: ThreadId| {
        let mut up = std::iter::successors(above(from), |it| above(*it)).take(most);
        !up.any(|it| it == from)
    };
    let placed = |thread: ThreadId| above(thread).filter(is_there).filter(|_| ends(thread));
    all.keys()
        .map(|thread| (*thread, placed(*thread)))
        .collect()
}

pub fn chosen(index: &Index, shows: &[Shows]) -> (Vec<Shows>, u32) {
    let known = known(index, shows);
    let mut all: Vec<_> = known.keys().copied().collect();
    all.sort_by_key(|thread| {
        let listed = &index.threads[thread];
        let newest = Reverse((listed.summary.last_active_ms, *thread));
        (!goes_on(listed), newest)
    });
    let mut there = BTreeSet::new();
    for thread in all {
        let up = std::iter::successors(Some(thread), |it| known[it]);
        let with_those_above: Vec<_> = up.take_while(|it| !there.contains(it)).collect();
        if there.len() + with_those_above.len() <= Worked::THREADS {
            there.extend(with_those_above);
        }
    }
    let omitted = known.len() - there.len();
    let mut shown = vec![];
    for thread in shows.iter().map(|its| its.thread) {
        if there.remove(&thread) {
            let below = known[&thread];
            shown.push(Shows { thread, below });
        }
    }
    (shown, omitted as u32)
}

struct Whole<'a> {
    part: Cow<'a, Part>,
    asked: &'a str,
    has_failed: bool,
}

fn parts(trail: &Trail) -> Vec<Whole<'_>> {
    let mut all: Vec<Whole> = vec![];
    for ask in &trail.asks {
        for part in &ask.parts {
            let is_empty = part.what.is_empty() && part.steps.is_empty() && part.files.is_empty();
            if is_empty && part.helpers.is_empty() {
                continue;
            }
            let last = all.last_mut();
            let same = last.filter(|it| !part.what.is_empty() && it.part.what == part.what);
            if let Some(last) = same {
                last.part.to_mut().goes_on(part);
                last.has_failed = ask.failed;
                continue;
            }
            all.push(Whole {
                part: Cow::Borrowed(part),
                asked: &ask.text,
                has_failed: ask.failed,
            });
        }
    }
    let before_last = all.len().saturating_sub(1);
    all[..before_last]
        .iter_mut()
        .for_each(|its| its.has_failed = false);
    all
}

impl Whole<'_> {
    fn is(&self) -> PartIs {
        match (
            self.part.to_ms.is_none() || self.part.is_going(),
            self.has_failed,
        ) {
            (_, true) => PartIs::Failed,
            (true, false) => PartIs::Going,
            (false, false) => PartIs::Done,
        }
    }

    fn to_ms(&self) -> Option<u64> {
        self.part.to_ms.filter(|_| self.is() != PartIs::Going)
    }
}

fn helper_is(its: &Helper) -> PartIs {
    match (its.is_going(), its.failed) {
        (true, _) => PartIs::Going,
        (false, true) => PartIs::Failed,
        (false, false) => PartIs::Done,
    }
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn doing(did: &Did) -> Doing {
    Doing {
        kind: did.kind,
        what: did.what.clone(),
        about: did.about.clone(),
    }
}

fn did(steps: &[Did], has_a_title: bool) -> Vec<DidSome> {
    let all = KINDS.into_iter().filter_map(|kind| {
        let mut those = steps.iter().filter(|did| did.kind == kind);
        let many = match kind {
            StepKind::Read | StepKind::Edit => {
                let files: BTreeSet<_> = those.clone().map(|did| &did.what).collect();
                files.len()
            }
            _ => those.clone().count(),
        };
        let last = those.next_back()?;
        Some(DidSome {
            kind,
            many: many as u32,
            last: (!has_a_title).then(|| doing(last)),
        })
    });
    all.collect()
}

fn brief(whole: &Whole) -> WorkedPart {
    let part = &*whole.part;
    let is = whole.is();
    let going = part.steps.iter().rev().find(|did| did.to_ms.is_none());
    let omitted_files = part.files.len().saturating_sub(WorkedPart::FILES);
    WorkedPart {
        id: part.id.to_string(),
        title: some(&part.what),
        state: is,
        from_ms: part.from_ms,
        to_ms: whole.to_ms(),
        did: did(&part.steps, !part.what.is_empty()),
        now: going.filter(|_| is == PartIs::Going).map(doing),
        result: part.steps.iter().rev().find_map(|did| did.result.clone()),
        files: part.files[omitted_files..].to_vec(),
        omitted_files: omitted_files as u32,
        omitted_steps: part.earlier,
        helpers: vec![],
    }
}

fn brief_helper(its: &Helper) -> WorkedHelper {
    let is = helper_is(its);
    WorkedHelper {
        id: its.id.clone(),
        title: some(&its.what),
        state: is,
        from_ms: its.from_ms,
        to_ms: its.to_ms.filter(|_| is != PartIs::Going),
        now: its.steps.last().filter(|_| is == PartIs::Going).map(doing),
        result: its.found.clone(),
    }
}

fn question(summary: &Summary, most: Option<usize>) -> Option<Question> {
    summary.question?;
    let said = summary.said.clone().unwrap_or_default();
    let whole = match summary.asked.is_empty() {
        true => &said,
        false => &summary.asked,
    };
    let choices = summary.choices.iter().take(MOST_CHOICES);
    Some(Question {
        text: most.map_or_else(|| whole.clone(), |most| cut(whole, most)),
        choices: choices.map(|it| cut(it, LONGEST_CHOICE)).collect(),
    })
}

fn problem(listed: &Listed) -> Option<String> {
    let has_failed = listed.status.went == Went::Failed;
    listed.summary.said.clone().filter(|_| has_failed)
}

fn sign_in_to(index: &Index, listed: &Listed) -> Option<String> {
    let needs_one = listed.status.needs == Some(Needs::SignIn);
    let profile = index.state.profiles.get(&listed.summary.profile);
    let name = profile.map(|its| its.harness.short_name().to_owned());
    name.filter(|_| needs_one)
}

fn waits(index: &Index, listed: &Listed, there: &BTreeSet<ThreadId>) -> Vec<WaitsFor> {
    let is_over = |thread: &ThreadId| {
        let its = index.threads.get(thread);
        its.is_none_or(|its| its.status.is_over())
    };
    let all = listed.summary.waits.iter();
    let all = all.filter_map(|wait| match &wait.what {
        Awaited::Threads { threads } => {
            let mut open = threads.iter().filter(|thread| !is_over(thread)).peekable();
            open.peek()?;
            let threads = open.filter(|its| there.contains(its)).copied().collect();
            Some(WaitsFor::Threads { threads })
        }
        Awaited::Checks { .. } => Some(WaitsFor::Checks),
        Awaited::Review { .. } => Some(WaitsFor::Review),
        Awaited::Build { .. } | Awaited::Time => wait.reason().map(|text| WaitsFor::Other {
            text: cut(text, LONGEST_TITLE),
        }),
        Awaited::Unknown => None,
    });
    let first = match listed.status.does {
        Does::InLine => Some(WaitsFor::Place),
        Does::Paused => Some(WaitsFor::Limit),
        Does::CutOff => Some(WaitsFor::CutOff),
        _ => None,
    };
    first.into_iter().chain(all).take(MOST_WAITS).collect()
}

fn pull_requests(summary: &Summary) -> Vec<PullRequestOfWork> {
    let mut all: Vec<_> = summary.pull_requests().collect();
    all.sort_by(|one, other| one.by_urgency(other));
    let first = all.into_iter().take(Work::PULL_REQUESTS);
    let first = first.map(|pr| PullRequestOfWork {
        number: pr.number,
        url: pr.url.clone(),
        state: pr.state,
        status: pr.status,
    });
    first.collect()
}

fn so_far(plan: &[PlanItem]) -> Option<PlanSoFar> {
    let many = |status| plan.iter().filter(|it| it.status == status).count() as u32;
    (!plan.is_empty()).then(|| PlanSoFar {
        done: many(PlanStatus::Done),
        doing: many(PlanStatus::Doing),
        of: plan.len() as u32,
    })
}

fn joined(spans: &[Span], most: usize) -> Vec<Span> {
    let mut all = spans.to_vec();
    while all.len() > most.max(1) {
        let long = |at: usize| {
            let to = all[at + 1].to_ms.unwrap_or(u64::MAX);
            to.saturating_sub(all[at].from_ms)
        };
        let at = (0..all.len() - 1).min_by_key(|at| long(*at));
        let at = at.expect("there are two at least");
        let next = all.remove(at + 1);
        all[at].to_ms = next.to_ms;
        if next.to_ms.is_none() {
            all[at].is = next.is;
        }
    }
    all
}

fn head(index: &Index, its: &Shows, among: &BTreeSet<ThreadId>) -> Work {
    let listed = &index.threads[&its.thread];
    let (summary, status) = (&listed.summary, &listed.status);
    let pull_requests = pull_requests(summary);
    let all_of_them = summary.pull_requests().count();
    Work {
        thread: its.thread,
        below: its.below,
        title: cut(&summary.title, LONGEST_TITLE),
        state: status.is,
        failed: status.went == Went::Failed,
        stopped: status.held.is_some(),
        away: status.is_away,
        needs: status.needs,
        sign_in_to: sign_in_to(index, listed),
        question: question(summary, Some(LONGEST_QUESTION))
            .filter(|_| status.needs == Some(Needs::Answer)),
        answer: None,
        problem: problem(listed),
        waits: waits(index, listed, among),
        until_ms: status.goes_on_ms,
        omitted_pull_requests: (all_of_them - pull_requests.len()) as u32,
        pull_requests,
        plan: None,
        from_ms: its.thread.created_ms(),
        to_ms: (!goes_on(listed)).then_some(summary.last_active_ms),
        spans: vec![],
        parts: vec![],
        omitted_parts: u32::MAX,
    }
}

pub struct Heads {
    pub items: Vec<Work>,
    pub omitted: u32,
}

impl Heads {
    pub fn of(index: &Index, shows: &[Shows]) -> Self {
        let (shown, omitted) = chosen(index, shows);
        let among: BTreeSet<_> = shown.iter().map(|its| its.thread).collect();
        let items = shown.iter().map(|its| head(index, its, &among)).collect();
        Self { items, omitted }
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        self.items.iter().map(|its| its.thread).collect()
    }
}

pub fn revision<'a>(
    index: &Index,
    newest: impl Fn(ThreadId) -> Option<u64>,
    threads: impl IntoIterator<Item = &'a ThreadId>,
) -> u64 {
    let mut all = DefaultHasher::new();
    for thread in threads {
        (thread, newest(*thread)).hash(&mut all);
        let Some(listed) = index.threads.get(thread) else {
            continue;
        };
        let Listed {
            summary, status, ..
        } = listed;
        (summary.seq, summary.last_active_ms, &summary.title).hash(&mut all);
        format!("{status:?}").hash(&mut all);
        for pr in summary.pull_requests() {
            (pr.number, &pr.url).hash(&mut all);
            format!("{:?}", pr.status).hash(&mut all);
        }
    }
    all.finish()
}

fn adds(work: Work, trail: &Trail, many: usize) -> Work {
    let goes_on = work.to_ms.is_none();
    Work {
        answer: trail.answer.clone().filter(|_| !goes_on),
        plan: so_far(&trail.plan),
        spans: joined(&trail.spans, Worked::SPANS / many),
        ..work
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Unit {
    is_over: bool,
    newest: Reverse<u64>,
    at: usize,
    part: usize,
    helper: Option<usize>,
}

pub fn overview(heads: Heads, trails: &BTreeMap<ThreadId, Arc<Trail>>) -> Worked {
    let Heads { items, mut omitted } = heads;
    let trail = |thread: &ThreadId| trails.get(thread).map(|trail| &**trail);
    let many = items.len().max(1);
    let items = items.into_iter().map(|work| match trail(&work.thread) {
        Some(trail) => adds(work, trail, many),
        None => work,
    });
    let mut items: Vec<_> = items.collect();
    let empty = Worked {
        items: vec![],
        omitted: u32::MAX,
    };
    let mut taken = size(&empty) + items.iter().map(size).sum::<usize>();
    while taken > Worked::LARGEST {
        let has_more_below = |its: &Work| items.iter().any(|it| it.below == Some(its.thread));
        let ends = items
            .iter()
            .enumerate()
            .filter(|(_, it)| !has_more_below(it));
        let oldest = ends.min_by_key(|(_, it)| (it.to_ms.is_none(), it.to_ms, it.from_ms));
        let (at, _) = oldest.expect("one is below all others");
        taken -= size(&items.remove(at));
        omitted += 1;
    }
    let whole: Vec<_> = items
        .iter()
        .map(|it| trail(&it.thread).map(parts).unwrap_or_default())
        .collect();
    let mut units = vec![];
    for (at, parts) in whole.iter().enumerate() {
        for (part, its) in parts.iter().enumerate() {
            let unit = |is: PartIs, newest, helper| Unit {
                is_over: is != PartIs::Going,
                newest: Reverse(newest),
                at,
                part,
                helper,
            };
            units.push(unit(its.is(), its.part.from_ms, None));
            let helpers = its.part.helpers.iter().enumerate();
            units.extend(helpers.map(|(helper, it)| unit(helper_is(it), it.from_ms, Some(helper))));
        }
    }
    units.sort_unstable();
    let mut picked = BTreeMap::<(usize, usize), (WorkedPart, Vec<(usize, WorkedHelper)>)>::new();
    let mut many = 0;
    for Unit {
        at, part, helper, ..
    } in units
    {
        if many == Worked::PARTS {
            break;
        }
        let its = &whole[at][part];
        let (_, helpers) = match picked.entry((at, part)) {
            Entry::Occupied(there) => there.into_mut(),
            Entry::Vacant(place) => {
                let new = brief(its);
                let its_size = size(&new);
                if taken + its_size > Worked::LARGEST {
                    break;
                }
                (many, taken) = (many + 1, taken + its_size);
                place.insert((new, vec![]))
            }
        };
        let Some(helper) = helper.filter(|_| many < Worked::PARTS) else {
            continue;
        };
        let new = brief_helper(&its.part.helpers[helper]);
        let its_size = size(&new);
        if taken + its_size > Worked::LARGEST {
            break;
        }
        (many, taken) = (many + 1, taken + its_size);
        helpers.push((helper, new));
    }
    for ((at, _), (mut part, mut helpers)) in picked {
        helpers.sort_by_key(|(at, _)| *at);
        part.helpers = helpers.into_iter().map(|(_, its)| its).collect();
        items[at].parts.push(part);
    }
    for (item, whole) in items.iter_mut().zip(&whole) {
        let earlier = trail(&item.thread).map_or(0, |trail| trail.earlier);
        item.omitted_parts = earlier + (whole.len() - item.parts.len()) as u32;
    }
    Worked { items, omitted }
}

pub fn details(listed: &Listed, thread: ThreadId, trail: Option<&Trail>) -> Details {
    let summary = &listed.summary;
    let asked = trail.and_then(|trail| trail.asks.last());
    let plan = trail.map(|trail| trail.plan.iter().take(MOST_PLANNED));
    let plan = plan.into_iter().flatten().map(|item| PlanItem {
        text: cut(&item.text, LONGEST_TITLE),
        status: item.status,
    });
    let asks = listed.status.needs == Some(Needs::Answer);
    let mut all = Details {
        thread,
        plan: plan.collect(),
        asked: asked.and_then(|ask| some(&ask.text)),
        answer: trail.and_then(|trail| trail.answer.clone()),
        problem: problem(listed),
        question: question(summary, None).filter(|_| asks),
        parts: vec![],
        omitted_parts: u32::MAX,
    };
    let whole = trail.map(parts).unwrap_or_default();
    let mut order: Vec<_> = (0..whole.len()).collect();
    order.sort_by_key(|at| {
        let its = &whole[*at];
        (its.is() != PartIs::Going, Reverse(its.part.from_ms))
    });
    let mut taken = size(&all);
    let mut picked = vec![];
    for at in order {
        let part = in_full(&whole[at]);
        let its_size = size(&part);
        if taken + its_size > Details::LARGEST {
            break;
        }
        taken += its_size;
        picked.push((at, part));
    }
    picked.sort_by_key(|(at, _)| *at);
    let left_out = (whole.len() - picked.len()) as u32;
    all.omitted_parts = trail.map_or(0, |trail| trail.earlier) + left_out;
    all.parts = picked.into_iter().map(|(_, part)| part).collect();
    all
}

fn in_full(whole: &Whole) -> PartDetails {
    let part = &*whole.part;
    let helpers = part.helpers.iter().map(|its| HelperDetails {
        id: its.id.clone(),
        title: some(&its.what),
        state: helper_is(its),
        from_ms: its.from_ms,
        to_ms: its.to_ms.filter(|_| helper_is(its) != PartIs::Going),
        result: its.found.clone(),
        steps: its.steps.clone(),
        omitted_steps: its.earlier,
    });
    PartDetails {
        id: part.id.to_string(),
        title: some(&part.what),
        asked: some(whole.asked),
        state: whole.is(),
        from_ms: part.from_ms,
        to_ms: whole.to_ms(),
        steps: part.steps.clone(),
        omitted_steps: part.earlier,
        files: part.files.clone(),
        helpers: helpers.collect(),
    }
}

#[cfg(test)]
mod tests;
