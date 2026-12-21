use super::{
    Asks, Is, Kind, Leads, Node, Trails,
    words::{did_what, doing, names_a_part, until, waits_for},
};
use crate::{
    answers::Answers,
    sidebar::{self, Row, Showing},
    subthreads,
};
use meh_link::api::{Index, Listed};
use meh_proto::{
    event::StepKind,
    id::ThreadId,
    thread::{Helper, Needs, Part, Spent, State, Trail, Went},
    ui::GraphBox,
};
use std::{borrow::Cow, cmp::Reverse, collections::BTreeMap};

#[derive(Clone, Copy)]
pub struct Seen<'a> {
    pub index: &'a Index,
    pub showing: &'a Showing,
    pub answers: &'a Answers,
    pub trails: &'a Trails,
    pub only_what_runs: bool,
    pub at_ms: Option<u64>,
    pub now_ms: u64,
}

pub fn ran(seen: &Seen, thread: ThreadId) -> Option<(u64, Option<u64>)> {
    let listed = seen.index.threads.get(&thread)?;
    let is_over = !stands(listed, listed.status.is).is_open();
    let to_ms = is_over.then_some(listed.summary.last_active_ms);
    Some((thread.created_ms(), to_ms))
}

pub fn wants(seen: &Seen, boxes: &[GraphBox], also: Option<ThreadId>) -> Vec<ThreadId> {
    let shown = boxes.iter().filter_map(|it| it.thread);
    let is_old = |thread: &ThreadId| {
        let newest = seen.index.threads.get(thread).map(|it| it.summary.seq);
        let known = seen.trails.get(thread).map(|trail| trail.seq);
        newest.is_some_and(|newest| known.is_none_or(|known| known < newest))
    };
    let mut wants: Vec<_> = shown.chain(also).filter(is_old).collect();
    let is_over = |thread: &ThreadId| {
        let listed = &seen.index.threads[thread];
        !stands(listed, listed.status.is).is_open()
    };
    wants.sort_by_key(|thread| (is_over(thread), Reverse(*thread)));
    wants.dedup();
    wants
}

pub fn nodes(seen: &Seen, boxes: &[GraphBox]) -> Vec<Node> {
    let family = Family::of(boxes);
    let mut grown = Grown {
        seen,
        boxes,
        family: &family,
        all: vec![],
    };
    for top in &family.tops {
        grown.takes_in(*top, None);
    }
    shown(seen, grown.all)
}

fn stands(listed: &Listed, state: State) -> Is {
    let status = &listed.status;
    match state {
        State::NeedsYou => Is::Asks,
        State::Failed => Is::Failed,
        State::Working => Is::Going,
        State::Later => Is::Waits,
        State::Unread | State::Quiet if status.went == Went::Failed => Is::Failed,
        State::Unread => Is::News,
        State::Quiet if status.held.is_some() => Is::Stopped,
        State::Quiet => Is::Done,
    }
}

struct Family {
    tops: Vec<usize>,
    below: Vec<Vec<usize>>,
}

impl Family {
    fn of(boxes: &[GraphBox]) -> Self {
        let mut known = BTreeMap::new();
        for (at, it) in boxes.iter().enumerate() {
            if let Some(id) = it.id() {
                known.entry(id).or_insert(at);
            }
        }
        let is_first = |at: usize| {
            let id = boxes[at].id();
            id.is_none_or(|id| known[&id] == at)
        };
        let above = |at: usize| known.get(boxes[at].below.as_ref()?).copied();
        let is_in_a_circle = |at: usize| {
            let mut up = std::iter::successors(above(at), |it| above(*it)).take(boxes.len());
            up.any(|it| it == at)
        };
        let mut below = vec![vec![]; boxes.len()];
        let mut tops = vec![];
        for at in (0..boxes.len()).filter(|at| is_first(*at)) {
            match above(at).filter(|_| !is_in_a_circle(at)) {
                Some(above) => below[above].push(at),
                None => tops.push(at),
            }
        }
        Self { tops, below }
    }
}

struct Grown<'a> {
    seen: &'a Seen<'a>,
    boxes: &'a [GraphBox],
    family: &'a Family,
    all: Vec<Node>,
}

struct Done<'a> {
    part: Cow<'a, Part>,
    asked: &'a str,
    is_last: bool,
    has_failed: bool,
}

impl Grown<'_> {
    fn is_there(&self, from_ms: u64) -> bool {
        self.seen.at_ms.is_none_or(|at| from_ms <= at)
    }

    fn is_over_by(&self, to_ms: Option<u64>) -> bool {
        to_ms.is_some_and(|to| self.seen.at_ms.is_none_or(|at| to <= at))
    }

    fn is(&self, thread: ThreadId, listed: &Listed) -> Is {
        let now = stands(listed, listed.status.is);
        let Some(at) = self.seen.at_ms else {
            return now;
        };
        let trail = self.seen.trails.get(&thread).map(|trail| &**trail);
        let spans = trail.map(|trail| trail.spans.as_slice());
        let spans = spans.filter(|spans| !spans.is_empty());
        let Some(spans) = spans else {
            let ends = ran(self.seen, thread).and_then(|(_, to)| to);
            return if self.is_over_by(ends) {
                now
            } else {
                Is::Going
            };
        };
        let is_then = |from: u64, to: Option<u64>| from <= at && to.is_none_or(|to| at < to);
        let then = spans.iter().find(|it| is_then(it.from_ms, it.to_ms));
        match then.map(|span| span.is) {
            Some(Spent::Working) => Is::Going,
            Some(Spent::Asking) => Is::Asks,
            None if spans.iter().any(|span| span.from_ms > at) => Is::Waits,
            None => now,
        }
    }

    fn takes_in(&mut self, at: usize, above: Option<usize>) {
        let it = &self.boxes[at];
        let Some(thread) = it.thread else {
            let node = self.all.len();
            self.all.push(Node {
                id: it.id().unwrap_or_else(|| format!("#{at}")),
                above,
                open: it.open.clone(),
                title: it.title.clone(),
                detail: it.detail.clone(),
                ..Node::default()
            });
            for below in &self.family.below[at] {
                self.takes_in(*below, Some(node));
            }
            return;
        };
        let known = self.seen.index.threads.get(&thread);
        let Some(listed) = known.filter(|_| self.is_there(thread.created_ms())) else {
            return;
        };
        let Some(row) = sidebar::in_a_box(self.seen.index, self.seen.showing, thread) else {
            return;
        };
        let is = self.is(thread, listed);
        let node = self.all.len();
        let trail = self.seen.trails.get(&thread).map(|trail| &**trail);
        self.all.push(Node {
            above,
            detail: match it.detail.is_empty() || is == Is::Asks {
                true => self.says(listed, is, trail, row.detail.clone()),
                false => it.detail.clone(),
            },
            ..self.thread(thread, listed, is, row)
        });
        let mut steps = trail.map(|trail| self.steps(trail, node, is, thread));
        let mut steps = steps.take().unwrap_or_default().into_iter().peekable();
        for below in self.by_time(at) {
            let began = self.boxes[below].thread.map(ThreadId::created_ms);
            while let Some(step) = steps.next_if(|it| began.is_some_and(|at| it.from_ms <= at)) {
                self.all.push(step);
            }
            self.takes_in(below, Some(node));
        }
        self.all.extend(steps);
    }

    fn by_time(&self, at: usize) -> Vec<usize> {
        let mut below = self.family.below[at].clone();
        let began = |it: &usize| self.boxes[*it].thread.map(ThreadId::created_ms);
        below.sort_by_key(|it| began(it).unwrap_or(u64::MAX));
        below
    }

    fn thread(&self, thread: ThreadId, listed: &Listed, is: Is, row: Row) -> Node {
        let summary = &listed.summary;
        let is_now = self.seen.at_ms.is_none();
        let trail = self.seen.trails.get(&thread).map(|trail| &**trail);
        let answered = self.seen.answers.on_its_way(thread);
        let asks = summary
            .question
            .filter(|_| is_now && listed.status.needs == Some(Needs::Answer))
            .map(|question| Asks {
                thread,
                question,
                whole: summary.asked.clone(),
                choices: summary.choices.clone(),
                answered: answered.map(|its| its.text.clone()),
            });
        let answer = trail.and_then(|trail| trail.answer.clone());
        let has_answer = is_now && matches!(is, Is::Done | Is::News);
        let plan = trail.map(|trail| trail.plan.clone());
        let plan = plan.filter(|_| is_now && is.is_open());
        Node {
            id: thread.to_string(),
            kind: Kind::Thread,
            thread: Some(thread),
            title: row.title,
            body: answer.filter(|_| has_answer).unwrap_or_default(),
            is,
            pr: row.pr.filter(|_| is_now),
            plan: plan.unwrap_or_default(),
            asks,
            from_ms: thread.created_ms(),
            to_ms: ran(self.seen, thread).and_then(|(_, to)| to),
            ..Node::default()
        }
    }

    fn says(&self, listed: &Listed, is: Is, trail: Option<&Trail>, detail: String) -> String {
        if self.seen.at_ms.is_some() {
            return String::new();
        }
        let doing = || {
            let parts = trail?.asks.last()?.parts.last()?;
            Some(parts.what.clone()).filter(|what| !what.is_empty())
        };
        match is {
            _ if listed.status.is_away => "Offline".to_owned(),
            Is::Asks => subthreads::asks(listed).unwrap_or_default(),
            Is::Failed => listed.summary.said.clone().unwrap_or_default(),
            Is::Waits => waits_for(self.seen.index, listed)
                .or_else(|| until(listed))
                .unwrap_or(detail),
            Is::Going => doing().unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn steps(&self, trail: &Trail, above: usize, is: Is, thread: ThreadId) -> Vec<Node> {
        let mut all = vec![];
        for Done {
            part,
            asked,
            is_last,
            has_failed,
        } in in_order(trail)
        {
            if !self.is_there(part.from_ms) {
                continue;
            }
            let is_open = !self.is_over_by(part.to_ms) || part.is_going();
            let is = match is {
                Is::Asks if is_open => Is::Waits,
                Is::Going if is_open => Is::Going,
                Is::Failed if is_last && has_failed => Is::Failed,
                _ if is_open => Is::Stopped,
                _ => Is::Done,
            };
            let helpers = part.helpers.iter();
            let helpers = helpers.filter_map(|it| self.helper(it, above, is, thread));
            all.push(Node {
                asked: asked.to_owned(),
                ..self.part(&part, above, is, thread)
            });
            all.extend(helpers);
        }
        all.sort_by_key(|node| node.from_ms);
        all
    }

    fn part(&self, part: &Part, above: usize, is: Is, thread: ThreadId) -> Node {
        let has = |kind: StepKind| part.steps.iter().any(|did| did.kind == kind);
        let kind = match () {
            () if !part.files.is_empty() || has(StepKind::Edit) => Kind::Edits,
            () if has(StepKind::Run) => Kind::Runs,
            () if has(StepKind::Read) || has(StepKind::Search) => Kind::Reads,
            () if part.helpers.is_empty() => Kind::Uses,
            () => Kind::Reads,
        };
        let is_over = matches!(is, Is::Done | Is::Stopped);
        let did = did_what(part, is_over);
        let steps = part.steps.iter().filter(|did| self.is_there(did.from_ms));
        let steps: Vec<_> = steps.cloned().collect();
        let going = steps.iter().rev().find(|did| did.to_ms.is_none());
        let going = going.filter(|_| is == Is::Going).map(doing);
        let (title, detail) = match part.what.is_empty() {
            true => match (names_a_part(part), going) {
                (name, Some(going)) if name != going => (name, going),
                (name, _) => (name, did),
            },
            false => (part.what.clone(), going.unwrap_or(did)),
        };
        let title = match title.is_empty() {
            true => "Started a helper".to_owned(),
            false => title,
        };
        let result = steps.iter().rev().find_map(|did| did.result.clone());
        Node {
            id: format!("{thread}/{}", part.id),
            above: Some(above),
            kind,
            title,
            detail,
            body: result.unwrap_or_default(),
            is,
            files: part.files.clone(),
            steps,
            earlier: part.earlier,
            from_ms: part.from_ms,
            to_ms: part.to_ms,
            ..Node::default()
        }
    }

    fn helper(&self, helper: &Helper, above: usize, is: Is, thread: ThreadId) -> Option<Node> {
        if !self.is_there(helper.from_ms) {
            return None;
        }
        let is_open = helper.is_going() || !self.is_over_by(helper.to_ms);
        let is = match is {
            Is::Going | Is::Waits if is_open => Is::Going,
            _ if is_open => Is::Stopped,
            _ if helper.failed => Is::Failed,
            _ => Is::Done,
        };
        let last = helper.steps.last().filter(|_| is == Is::Going);
        Some(Node {
            id: format!("{thread}/{}", helper.id),
            above: Some(above),
            kind: Kind::Helper,
            title: match helper.what.is_empty() {
                true => "Helper".to_owned(),
                false => helper.what.clone(),
            },
            detail: last.map_or_else(|| "Helper".to_owned(), doing),
            body: helper.found.clone().unwrap_or_default(),
            is,
            steps: helper.steps.clone(),
            earlier: helper.earlier,
            from_ms: helper.from_ms,
            to_ms: helper.to_ms,
            ..Node::default()
        })
    }
}

fn in_order(trail: &Trail) -> Vec<Done<'_>> {
    let mut all: Vec<Done> = vec![];
    for ask in &trail.asks {
        for part in &ask.parts {
            let is_empty = part.what.is_empty() && part.steps.is_empty();
            if is_empty && part.files.is_empty() && part.helpers.is_empty() {
                continue;
            }
            let last = all.last_mut();
            let goes_on = last.filter(|it| !part.what.is_empty() && it.part.what == part.what);
            if let Some(last) = goes_on {
                last.part.to_mut().goes_on(part);
                last.has_failed = ask.failed;
                continue;
            }
            all.push(Done {
                part: Cow::Borrowed(part),
                asked: &ask.text,
                is_last: false,
                has_failed: ask.failed,
            });
        }
    }
    if let Some(last) = all.last_mut() {
        last.is_last = true;
    }
    all
}

fn shown(seen: &Seen, mut all: Vec<Node>) -> Vec<Node> {
    let mut is_busy: Vec<_> = all.iter().map(|node| node.is.is_busy()).collect();
    for at in (0..all.len()).rev() {
        let own = match all[at].is {
            Is::Asks => Leads::ToYou,
            Is::Failed => Leads::ToAFailure,
            Is::Going => Leads::ToWork,
            _ => Leads::Nowhere,
        };
        all[at].leads = all[at].leads.max(own);
        if let Some(above) = all[at].above {
            all[above].leads = all[above].leads.max(all[at].leads);
            is_busy[above] |= is_busy[at];
        }
    }
    if !seen.only_what_runs {
        return all;
    }
    let mut places = vec![None; all.len()];
    let mut shown: Vec<Node> = vec![];
    for (at, mut node) in all.into_iter().enumerate().filter(|(at, _)| is_busy[*at]) {
        node.above = node.above.and_then(|above| places[above]);
        places[at] = Some(shown.len());
        shown.push(node);
    }
    shown
}

#[cfg(test)]
mod tests;
