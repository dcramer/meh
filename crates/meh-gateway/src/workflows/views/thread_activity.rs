use meh_link::api::{
    Index, Listed, ancestors,
    thread_activity::{
        ActivityGroup, ActivityGroupDetails, Interval, PlanItem, PlanProgress, PullRequestStatus,
        Question, RunState, StepCount, StepSummary, Subagent, SubagentDetails, ThreadActivities,
        ThreadActivity, ThreadDetails, WaitingOn,
    },
};
use meh_proto::{
    event::{self, Awaited, PlanStatus, StepKind},
    id::ThreadId,
    thread::{
        ActivityLog, Does, Needs, Span, State, StepEntry, SubagentEntry, Summary, ThreadTarget,
        Went, WorkSegment,
    },
};
use serde::Serialize;
use serde_json::json;
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    iter::once,
    sync::Arc,
};

const MAX_TITLE_CHARS: usize = 200;
const MAX_QUESTION_CHARS: usize = 400;
const MAX_SUMMARY_CHARS: usize = 2_000;
const MAX_DETAIL_CHARS: usize = 16_000;
const MAX_CHOICE_CHARS: usize = 100;
const MAX_CHOICES: usize = 9;
const MAX_WAITING_ON: usize = 5;
const MAX_PLAN_ITEMS: usize = 100;
const KINDS: [StepKind; 5] = [
    StepKind::Read,
    StepKind::Search,
    StepKind::Edit,
    StepKind::Run,
    StepKind::Other,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadNode {
    pub thread: ThreadId,
    pub parent: Option<ThreadId>,
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_owned(),
    }
}

fn size(of: &impl Serialize) -> usize {
    serde_json::to_vec(of).map_or(usize::MAX / 2, |its| its.len() + 1)
}

fn is_unfinished(listed: &Listed) -> bool {
    matches!(
        listed.status.is,
        State::Working | State::NeedsYou | State::Later
    )
}

fn resolve_parents(index: &Index, nodes: &[ThreadNode]) -> BTreeMap<ThreadId, Option<ThreadId>> {
    let mut all = BTreeMap::new();
    for node in nodes
        .iter()
        .filter(|node| index.threads.contains_key(&node.thread))
    {
        all.entry(node.thread).or_insert(node.parent);
    }
    let parent = |thread: ThreadId| all.get(&thread).copied().flatten();
    let is_known = |thread: &ThreadId| all.contains_key(thread);
    let is_in_a_cycle = |from: ThreadId| {
        let top = ancestors(from, parent).last().unwrap_or(from);
        parent(top) == Some(from)
    };
    let resolved = |thread: ThreadId| {
        let its = parent(thread).filter(is_known);
        its.filter(|_| !is_in_a_cycle(thread))
    };
    all.keys()
        .map(|thread| (*thread, resolved(*thread)))
        .collect()
}

pub fn select_threads(index: &Index, nodes: &[ThreadNode]) -> (Vec<ThreadNode>, u32) {
    let parents = resolve_parents(index, nodes);
    let mut all: Vec<_> = parents.keys().copied().collect();
    all.sort_by_key(|thread| {
        let listed = &index.threads[thread];
        let newest = Reverse((listed.summary.last_active_ms, *thread));
        (!is_unfinished(listed), newest)
    });
    let mut selected = BTreeSet::new();
    for thread in all {
        let line = once(thread).chain(ancestors(thread, |id| parents[&id]));
        let branch: Vec<_> = line.take_while(|it| !selected.contains(it)).collect();
        if selected.len() + branch.len() <= ThreadActivities::MAX_THREADS {
            selected.extend(branch);
        }
    }
    let omitted = parents.len() - selected.len();
    let mut ordered = vec![];
    for thread in nodes.iter().map(|node| node.thread) {
        if selected.remove(&thread) {
            let parent = parents[&thread];
            ordered.push(ThreadNode { thread, parent });
        }
    }
    (ordered, omitted as u32)
}

struct Group<'a> {
    part: Cow<'a, WorkSegment>,
    prompt: &'a str,
    has_failed: bool,
}

fn groups(trail: &ActivityLog) -> Vec<Group<'_>> {
    let mut all: Vec<Group> = vec![];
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
            all.push(Group {
                part: Cow::Borrowed(part),
                prompt: &ask.text,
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

impl Group<'_> {
    fn state(&self) -> RunState {
        match (
            self.part.to_ms.is_none() || self.part.is_going(),
            self.has_failed,
        ) {
            (_, true) => RunState::Failed,
            (true, false) => RunState::Running,
            (false, false) => RunState::Done,
        }
    }

    fn ended_ms(&self) -> Option<u64> {
        let ended_ms = self.part.to_ms;
        ended_ms.filter(|_| self.state() != RunState::Running)
    }
}

fn subagent_state(helper: &SubagentEntry) -> RunState {
    match (helper.is_going(), helper.failed) {
        (true, _) => RunState::Running,
        (false, true) => RunState::Failed,
        (false, false) => RunState::Done,
    }
}

fn subagent_ended_ms(helper: &SubagentEntry) -> Option<u64> {
    let is_running = subagent_state(helper) == RunState::Running;
    helper.to_ms.filter(|_| !is_running)
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn step_counts(steps: &[StepEntry]) -> Vec<StepCount> {
    let all = KINDS.into_iter().filter_map(|kind| {
        let mut matching = steps.iter().filter(|step| step.kind == kind);
        let count = match kind {
            StepKind::Read | StepKind::Edit => {
                let files: BTreeSet<_> = matching.clone().map(|step| &step.what).collect();
                files.len()
            }
            _ => matching.clone().count(),
        };
        let last = matching.next_back()?;
        Some(StepCount {
            kind,
            count: count as u32,
            last: last.into(),
        })
    });
    all.collect()
}

fn activity_group(group: &Group) -> ActivityGroup {
    let part = &*group.part;
    let state = group.state();
    let current = part.steps.iter().rev().find(|step| step.to_ms.is_none());
    let current = current.filter(|_| state == RunState::Running);
    let omitted_files = part.files.len().saturating_sub(ActivityGroup::MAX_FILES);
    let results = part.steps.iter().rev();
    ActivityGroup {
        id: part.id.to_string(),
        title: non_empty(&part.what),
        state,
        started_ms: part.from_ms,
        ended_ms: group.ended_ms(),
        step_counts: step_counts(&part.steps),
        current_step: current.map(StepSummary::from),
        result: results.into_iter().find_map(|step| step.result.clone()),
        files: part.files[omitted_files..].to_vec(),
        omitted_files: omitted_files as u32,
        omitted_steps: part.earlier,
        subagents: vec![],
    }
}

fn activity_subagent(helper: &SubagentEntry) -> Subagent {
    let state = subagent_state(helper);
    let current = helper.steps.last().filter(|_| state == RunState::Running);
    Subagent {
        id: helper.id.clone(),
        title: non_empty(&helper.what),
        state,
        started_ms: helper.from_ms,
        ended_ms: subagent_ended_ms(helper),
        current_step: current.map(StepSummary::from),
        result: helper.found.clone(),
    }
}

fn question(summary: &Summary, max_chars: usize) -> Option<Question> {
    summary.question?;
    let said = summary.said.clone().unwrap_or_default();
    let text = match summary.asked.is_empty() {
        true => &said,
        false => &summary.asked,
    };
    let choices = summary.choices.iter().take(MAX_CHOICES);
    Some(Question {
        text: truncate(text, max_chars),
        choices: choices.map(|it| truncate(it, MAX_CHOICE_CHARS)).collect(),
    })
}

fn problem(listed: &Listed, max_chars: usize) -> Option<String> {
    let has_failed = listed.status.went == Went::Failed;
    let said = listed.summary.said.as_ref().filter(|_| has_failed);
    said.map(|said| truncate(said, max_chars))
}

fn answer(trail: &ActivityLog, max_chars: usize) -> Option<String> {
    let answer = trail.answer.as_ref();
    answer.map(|answer| truncate(answer, max_chars))
}

fn sign_in_to(index: &Index, listed: &Listed) -> Option<String> {
    let needs_one = listed.status.needs == Some(Needs::SignIn);
    let profile = index.state.profiles.get(&listed.summary.profile);
    let name = profile.map(|its| its.harness.short_name().to_owned());
    name.filter(|_| needs_one)
}

fn waiting_on(index: &Index, listed: &Listed, included: &BTreeSet<ThreadId>) -> Vec<WaitingOn> {
    let is_over = |thread: &ThreadId| {
        let its = index.threads.get(thread);
        its.is_none_or(|its| its.status.is_over())
    };
    let all = listed.summary.waits.iter();
    let all = all.filter_map(|wait| match &wait.what {
        Awaited::Threads { threads } => {
            let mut open = threads.iter().filter(|thread| !is_over(thread)).peekable();
            open.peek()?;
            let threads = open.filter(|its| included.contains(its)).copied().collect();
            Some(WaitingOn::Threads { threads })
        }
        Awaited::Checks { .. } => Some(WaitingOn::Checks),
        Awaited::Review { .. } => Some(WaitingOn::Review),
        Awaited::Build { .. } | Awaited::Time | Awaited::Event { .. } => {
            wait.reason().map(|text| WaitingOn::Other {
                text: truncate(text, MAX_TITLE_CHARS),
            })
        }
        Awaited::Unknown => None,
    });
    let first = match listed.status.does {
        Does::InLine => Some(WaitingOn::Queue),
        Does::Paused => Some(WaitingOn::UsageLimit),
        Does::CutOff => Some(WaitingOn::Interruption),
        _ => None,
    };
    first.into_iter().chain(all).take(MAX_WAITING_ON).collect()
}

fn pull_requests(summary: &Summary) -> Vec<PullRequestStatus> {
    let mut all: Vec<_> = summary.pull_requests().collect();
    all.sort_by(|one, other| one.by_urgency(other));
    let first = all.into_iter().take(ThreadActivity::MAX_PULL_REQUESTS);
    let first = first.map(|pr| PullRequestStatus {
        number: pr.number,
        url: pr.url.clone(),
        state: pr.state,
        status: pr.status.into(),
    });
    first.collect()
}

fn plan_progress(plan: &[event::PlanItem]) -> Option<PlanProgress> {
    let count = |status| plan.iter().filter(|it| it.status == status).count() as u32;
    (!plan.is_empty()).then(|| PlanProgress {
        done: count(PlanStatus::Done),
        in_progress: count(PlanStatus::Doing),
        total: plan.len() as u32,
    })
}

fn merge_intervals(spans: &[Span], max: usize) -> Vec<Interval> {
    let mut all = spans.to_vec();
    while all.len() > max.max(1) {
        let duration = |at: usize| {
            let to = all[at + 1].to_ms.unwrap_or(u64::MAX);
            to.saturating_sub(all[at].from_ms)
        };
        let at = (0..all.len() - 1).min_by_key(|at| duration(*at));
        let at = at.expect("there are two at least");
        let next = all.remove(at + 1);
        all[at].to_ms = next.to_ms;
        if next.to_ms.is_none() {
            all[at].is = next.is;
        }
    }
    all.iter().map(Interval::from).collect()
}

fn activity_head(
    index: &Index,
    node: &ThreadNode,
    included: &BTreeSet<ThreadId>,
) -> ThreadActivity {
    let listed = &index.threads[&node.thread];
    let (summary, status) = (&listed.summary, &listed.status);
    let pull_requests = pull_requests(summary);
    let total = summary.pull_requests().count();
    ThreadActivity {
        thread: node.thread,
        parent: node.parent,
        title: truncate(&summary.title, MAX_TITLE_CHARS),
        state: status.is,
        failed: status.went == Went::Failed,
        stopped: status.held.is_some(),
        offline: status.is_away,
        needs: status.needs,
        sign_in_to: sign_in_to(index, listed),
        question: question(summary, MAX_QUESTION_CHARS)
            .filter(|_| status.needs == Some(Needs::Answer)),
        answer: None,
        problem: problem(listed, MAX_SUMMARY_CHARS),
        waiting_on: waiting_on(index, listed, included),
        resumes_ms: status.goes_on_ms,
        omitted_pull_requests: (total - pull_requests.len()) as u32,
        pull_requests,
        plan: None,
        started_ms: node.thread.created_ms(),
        ended_ms: (!is_unfinished(listed)).then_some(summary.last_active_ms),
        intervals: vec![],
        groups: vec![],
        omitted_groups: u32::MAX,
    }
}

pub struct ActivityHeads {
    pub items: Vec<ThreadActivity>,
    pub omitted: u32,
}

impl ActivityHeads {
    pub fn of(index: &Index, nodes: &[ThreadNode]) -> Self {
        let (selected, omitted) = select_threads(index, nodes);
        let included: BTreeSet<_> = selected.iter().map(|node| node.thread).collect();
        let items = selected.iter();
        let items = items.map(|node| activity_head(index, node, &included));
        Self {
            items: items.collect(),
            omitted,
        }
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
    let included: BTreeSet<_> = threads.into_iter().copied().collect();
    let mut all = DefaultHasher::new();
    for &thread in &included {
        (thread, newest(thread)).hash(&mut all);
        let Some(Listed {
            summary, target, ..
        }) = index.threads.get(&thread)
        else {
            continue;
        };
        (
            summary.seq,
            summary.last_active_ms,
            summary.archived.is_some(),
        )
            .hash(&mut all);
        match target {
            ThreadTarget::Project(id) => id.hash(&mut all),
            ThreadTarget::Space(id) => ("space", id).hash(&mut all),
            ThreadTarget::Chat(id) => ("chat", id).hash(&mut all),
        }
        let node = ThreadNode {
            thread,
            parent: None,
        };
        let head = activity_head(index, &node, &included);
        json!(head).to_string().hash(&mut all);
    }
    all.finish()
}

fn with_trail(activity: ThreadActivity, trail: &ActivityLog, threads: usize) -> ThreadActivity {
    let is_unfinished = activity.ended_ms.is_none();
    ThreadActivity {
        answer: answer(trail, MAX_SUMMARY_CHARS).filter(|_| !is_unfinished),
        plan: plan_progress(&trail.plan),
        intervals: merge_intervals(&trail.spans, ThreadActivities::MAX_INTERVALS / threads),
        ..activity
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    is_over: bool,
    newest: Reverse<u64>,
    thread: usize,
    group: usize,
    subagent: Option<usize>,
}

fn drop_oldest(items: &mut Vec<ThreadActivity>, omitted: &mut u32) -> usize {
    let envelope = ThreadActivities {
        items: vec![],
        omitted: u32::MAX,
    };
    let mut total = size(&envelope) + items.iter().map(size).sum::<usize>();
    while total > ThreadActivities::MAX_BYTES {
        let has_children = |parent: &ThreadActivity| {
            let mut all = items.iter();
            all.any(|it| it.parent == Some(parent.thread))
        };
        let leaves = items.iter().enumerate().filter(|(_, it)| !has_children(it));
        let oldest =
            leaves.min_by_key(|(_, it)| (it.ended_ms.is_none(), it.ended_ms, it.started_ms));
        let (at, _) = oldest.expect("a tree has a leaf");
        total -= size(&items.remove(at));
        *omitted += 1;
    }
    total
}

fn candidates(groups: &[Vec<Group>]) -> Vec<Candidate> {
    let mut all = vec![];
    for (thread, groups) in groups.iter().enumerate() {
        for (group, its) in groups.iter().enumerate() {
            let candidate = |state: RunState, started_ms, subagent| Candidate {
                is_over: state != RunState::Running,
                newest: Reverse(started_ms),
                thread,
                group,
                subagent,
            };
            all.push(candidate(its.state(), its.part.from_ms, None));
            let helpers = its.part.helpers.iter().enumerate();
            all.extend(helpers.map(|(subagent, helper)| {
                candidate(subagent_state(helper), helper.from_ms, Some(subagent))
            }));
        }
    }
    all.sort_unstable();
    all
}

pub fn overview(
    heads: ActivityHeads,
    trails: &BTreeMap<ThreadId, Arc<ActivityLog>>,
) -> ThreadActivities {
    let ActivityHeads { items, mut omitted } = heads;
    let trail = |thread: &ThreadId| trails.get(thread).map(|trail| &**trail);
    let count = items.len().max(1);
    let items = items
        .into_iter()
        .map(|activity| match trail(&activity.thread) {
            Some(trail) => with_trail(activity, trail, count),
            None => activity,
        });
    let mut items: Vec<_> = items.collect();
    let mut total = drop_oldest(&mut items, &mut omitted);
    let groups: Vec<_> = items
        .iter()
        .map(|it| trail(&it.thread).map(groups).unwrap_or_default())
        .collect();
    let mut picked = BTreeMap::<(usize, usize), (ActivityGroup, Vec<(usize, Subagent)>)>::new();
    let mut count = 0;
    for Candidate {
        thread,
        group,
        subagent,
        ..
    } in candidates(&groups)
    {
        if count == ThreadActivities::MAX_GROUPS {
            break;
        }
        let its = &groups[thread][group];
        let (_, subagents) = match picked.entry((thread, group)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let new = activity_group(its);
                let new_size = size(&new);
                if total + new_size > ThreadActivities::MAX_BYTES {
                    continue;
                }
                (count, total) = (count + 1, total + new_size);
                entry.insert((new, vec![]))
            }
        };
        let Some(subagent) = subagent.filter(|_| count < ThreadActivities::MAX_GROUPS) else {
            continue;
        };
        let new = activity_subagent(&its.part.helpers[subagent]);
        let new_size = size(&new);
        if total + new_size > ThreadActivities::MAX_BYTES {
            continue;
        }
        (count, total) = (count + 1, total + new_size);
        subagents.push((subagent, new));
    }
    for ((thread, _), (mut group, mut subagents)) in picked {
        subagents.sort_by_key(|(at, _)| *at);
        group.subagents = subagents.into_iter().map(|(_, its)| its).collect();
        items[thread].groups.push(group);
    }
    for (item, groups) in items.iter_mut().zip(&groups) {
        let earlier = trail(&item.thread).map_or(0, |trail| trail.earlier);
        item.omitted_groups = earlier + (groups.len() - item.groups.len()) as u32;
    }
    ThreadActivities { items, omitted }
}

pub fn thread_details(
    listed: &Listed,
    thread: ThreadId,
    trail: Option<&ActivityLog>,
) -> ThreadDetails {
    let summary = &listed.summary;
    let prompt = trail.and_then(|trail| trail.asks.last());
    let plan = trail.map(|trail| trail.plan.iter().take(MAX_PLAN_ITEMS));
    let plan = plan.into_iter().flatten().map(|item| PlanItem {
        text: truncate(&item.text, MAX_TITLE_CHARS),
        status: item.status.into(),
    });
    let needs_answer = listed.status.needs == Some(Needs::Answer);
    let mut all = ThreadDetails {
        thread,
        plan: plan.collect(),
        prompt: prompt.and_then(|ask| non_empty(&truncate(&ask.text, MAX_DETAIL_CHARS))),
        answer: trail.and_then(|trail| answer(trail, MAX_DETAIL_CHARS)),
        problem: problem(listed, MAX_DETAIL_CHARS),
        question: question(summary, MAX_DETAIL_CHARS).filter(|_| needs_answer),
        groups: vec![],
        omitted_groups: u32::MAX,
    };
    let groups = trail.map(groups).unwrap_or_default();
    let mut order: Vec<_> = (0..groups.len()).collect();
    order.sort_by_key(|at| {
        let group = &groups[*at];
        (
            group.state() != RunState::Running,
            Reverse(group.part.from_ms),
        )
    });
    let mut total = size(&all);
    let mut picked = vec![];
    for at in order {
        let group = group_details(&groups[at]);
        let group_size = size(&group);
        if total + group_size > ThreadDetails::MAX_BYTES {
            continue;
        }
        total += group_size;
        picked.push((at, group));
    }
    picked.sort_by_key(|(at, _)| *at);
    let omitted = (groups.len() - picked.len()) as u32;
    all.omitted_groups = trail.map_or(0, |trail| trail.earlier) + omitted;
    all.groups = picked.into_iter().map(|(_, group)| group).collect();
    all
}

fn group_details(group: &Group) -> ActivityGroupDetails {
    let part = &*group.part;
    let subagents = part.helpers.iter().map(|helper| SubagentDetails {
        id: helper.id.clone(),
        title: non_empty(&helper.what),
        state: subagent_state(helper),
        started_ms: helper.from_ms,
        ended_ms: subagent_ended_ms(helper),
        result: helper.found.clone(),
        steps: helper.steps.iter().map(Into::into).collect(),
        omitted_steps: helper.earlier,
    });
    ActivityGroupDetails {
        id: part.id.to_string(),
        title: non_empty(&part.what),
        prompt: non_empty(&truncate(group.prompt, MAX_DETAIL_CHARS)),
        state: group.state(),
        started_ms: part.from_ms,
        ended_ms: group.ended_ms(),
        steps: part.steps.iter().map(Into::into).collect(),
        omitted_steps: part.earlier,
        files: part.files.clone(),
        subagents: subagents.collect(),
    }
}

#[cfg(test)]
mod tests;
