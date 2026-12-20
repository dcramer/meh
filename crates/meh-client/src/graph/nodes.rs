use super::{
    Asks, Is, Kind, Leads, Node, Opens, Tick, Trails,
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
    thread::{Ask, Helper, Needs, Part, Spent, State, Trail, Went},
    ui::GraphBox,
};
use std::collections::BTreeMap;

const ASKS_SHOWN: usize = 4;
const PARTS_SHOWN: usize = 3;
const FEWEST_TICKS: usize = 3;

#[derive(Clone, Copy)]
pub struct Seen<'a> {
    pub index: &'a Index,
    pub showing: &'a Showing,
    pub answers: &'a Answers,
    pub trails: &'a Trails,
    pub folds: &'a Opens,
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
    let ids: Vec<_> = boxes.iter().filter_map(GraphBox::id).collect();
    let is_top = |it: &GraphBox| it.below.as_ref().is_none_or(|below| !ids.contains(below));
    let shown = boxes.iter().filter_map(|it| {
        let thread = it.thread?;
        let listed = seen.index.threads.get(&thread)?;
        let is_open = stands(listed, listed.status.is).is_open();
        (is_open || is_top(it)).then_some(thread)
    });
    let is_old = |thread: &ThreadId| {
        let newest = seen.index.threads.get(thread).map(|it| it.summary.seq);
        let known = seen.trails.get(thread).map(|trail| trail.seq);
        newest.is_some_and(|newest| known.is_none_or(|known| known < newest))
    };
    let mut wants: Vec<_> = shown.chain(also).filter(is_old).collect();
    wants.sort_unstable();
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
        grown.takes_in(*top, None, true);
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

#[derive(Default)]
struct Places {
    asks: BTreeMap<u64, usize>,
    parts: BTreeMap<u64, usize>,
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
        let trail = self.seen.trails.get(&thread);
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

    fn is_finished(&self, at: usize) -> Option<(ThreadId, &Listed, Is)> {
        let thread = self.boxes[at].thread?;
        let listed = self.seen.index.threads.get(&thread)?;
        let is = self.is(thread, listed);
        let is_over = matches!(is, Is::Done | Is::Stopped | Is::News);
        let mut below = self.family.below[at].iter();
        (is_over && below.all(|it| self.is_finished(*it).is_some())).then_some((thread, listed, is))
    }

    fn takes_in(&mut self, at: usize, above: Option<usize>, is_top: bool) {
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
                self.takes_in(*below, Some(node), false);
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
        let trail = self.seen.trails.get(&thread);
        self.all.push(Node {
            above,
            detail: match it.detail.is_empty() || is == Is::Asks {
                true => self.says(listed, is, trail, row.detail.clone()),
                false => it.detail.clone(),
            },
            ..self.thread(thread, listed, is, row)
        });
        let places = match trail {
            Some(trail) if is_top => self.asks(trail, node, is),
            Some(trail) => {
                let parts = trail.asks.iter().flat_map(|ask| &ask.parts);
                self.parts(&parts.collect::<Vec<_>>(), node, is, thread)
            }
            None => Places::default(),
        };
        self.those_it_started(at, node, trail, &places);
    }

    fn thread(&self, thread: ThreadId, listed: &Listed, is: Is, row: Row) -> Node {
        let summary = &listed.summary;
        let is_now = self.seen.at_ms.is_none();
        let trail = self.seen.trails.get(&thread);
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

    fn asks(&mut self, trail: &Trail, thread: usize, is: Is) -> Places {
        let its = self.all[thread].thread.expect("it's a thread");
        let there = trail.asks.iter().filter(|ask| self.is_there(ask.from_ms));
        let there: Vec<_> = there.collect();
        let has_open_threads = |ask: &Ask| {
            let started = trail.started.iter().filter(|it| it.ask == ask.id);
            started
                .filter_map(|it| {
                    let listed = self.seen.index.threads.get(&it.thread)?;
                    Some(self.is(it.thread, listed))
                })
                .any(Is::is_open)
        };
        let id = format!("{its}/asked");
        let keeps = |ask: &&Ask| !self.is_over_by(ask.to_ms) || has_open_threads(ask);
        let (earlier, shown) = self.split(&id, there, ASKS_SHOWN, keeps);
        let mut places = Places::default();
        if !earlier.is_empty() {
            self.earlier(id, "Asked before", thread, earlier[0].from_ms);
        }
        let newest = shown.last().map(|ask| ask.id);
        for ask in shown {
            let node = self.all.len();
            let is_over = self.is_over_by(ask.to_ms);
            self.all.push(Node {
                id: format!("{its}/{}", ask.id),
                above: Some(thread),
                kind: Kind::Asked,
                title: match ask.text.is_empty() {
                    true => "Carried on".to_owned(),
                    false => ask.text.clone(),
                },
                is_folded: (newest == Some(ask.id)).then_some(false),
                from_ms: ask.from_ms,
                to_ms: ask.to_ms,
                ..Node::default()
            });
            places.asks.insert(ask.id, node);
            let is = match is {
                Is::Failed if ask.failed && newest == Some(ask.id) => Is::Failed,
                _ if is_over => Is::Done,
                is => is,
            };
            let parts: Vec<_> = ask.parts.iter().collect();
            places.parts.extend(self.parts(&parts, node, is, its).parts);
        }
        places
    }

    fn split<'t, T>(
        &self,
        id: &str,
        all: Vec<&'t T>,
        most: usize,
        keeps: impl Fn(&&'t T) -> bool,
    ) -> (Vec<&'t T>, Vec<&'t T>) {
        if self.seen.folds.get(id) == Some(&false) {
            return (vec![], all);
        }
        let from = all.len().saturating_sub(most);
        let (mut earlier, mut shown) = (vec![], vec![]);
        for (at, it) in all.iter().enumerate() {
            match at < from && !keeps(it) {
                true => earlier.push(*it),
                false => shown.push(*it),
            }
        }
        match earlier.len() {
            0 | 1 => (vec![], all),
            _ => (earlier, shown),
        }
    }

    fn earlier(&mut self, id: String, title: &str, above: usize, from_ms: u64) {
        self.all.push(Node {
            id,
            above: Some(above),
            kind: Kind::Earlier,
            title: title.to_owned(),
            from_ms,
            ..Node::default()
        });
    }

    fn parts(&mut self, parts: &[&Part], above: usize, is: Is, thread: ThreadId) -> Places {
        let there = parts.iter().filter(|part| self.is_there(part.from_ms));
        let there: Vec<_> = there.copied().collect();
        let is_open = |part: &Part| !self.is_over_by(part.to_ms) || part.is_going();
        let id = format!("{}/earlier", self.all[above].id);
        let last = there.last().map(|part| part.id);
        let (earlier, shown) = self.split(&id, there, PARTS_SHOWN, |part| is_open(part));
        if !earlier.is_empty() {
            self.earlier(id, "Earlier steps", above, earlier[0].from_ms);
        }
        let mut places = Places::default();
        let says_something = |part: &&Part| {
            let is_empty = part.what.is_empty() && part.steps.is_empty();
            !(is_empty && part.files.is_empty() && part.helpers.is_empty())
        };
        for part in shown.into_iter().filter(says_something) {
            let is_open = !self.is_over_by(part.to_ms) || part.is_going();
            let is = match is {
                Is::Asks if is_open => Is::Waits,
                Is::Going if is_open => Is::Going,
                Is::Failed if last == Some(part.id) => Is::Failed,
                _ if is_open => Is::Stopped,
                _ => Is::Done,
            };
            let node = self.all.len();
            self.all.push(self.part(part, above, is, thread));
            places.parts.insert(part.id, node);
            for helper in &part.helpers {
                self.helper(helper, node, is, thread);
            }
        }
        places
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
        let did = did_what(part);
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

    fn helper(&mut self, helper: &Helper, above: usize, is: Is, thread: ThreadId) {
        if !self.is_there(helper.from_ms) {
            return;
        }
        let is_open = helper.is_going() || !self.is_over_by(helper.to_ms);
        let is = match is {
            Is::Going | Is::Waits if is_open => Is::Going,
            _ if is_open => Is::Stopped,
            _ if helper.failed => Is::Failed,
            _ => Is::Done,
        };
        let last = helper.steps.last().filter(|_| is == Is::Going);
        self.all.push(Node {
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
        });
    }

    fn those_it_started(&mut self, at: usize, node: usize, trail: Option<&Trail>, places: &Places) {
        let started = trail.map(|trail| trail.started.as_slice());
        let started = started.unwrap_or_default().iter();
        let started: BTreeMap<_, _> = started.map(|it| (it.thread, it)).collect();
        let mut done: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for below in self.family.below[at].clone() {
            let its = self.boxes[below].thread;
            let its = its.and_then(|thread| started.get(&thread));
            let ask = its.and_then(|it| places.asks.get(&it.ask));
            let part = its.and_then(|it| places.parts.get(&it.part));
            if self.is_finished(below).is_some() {
                done.entry(*ask.unwrap_or(&node)).or_default().push(below);
                continue;
            }
            let above = part.or(ask).unwrap_or(&node);
            self.takes_in(below, Some(*above), false);
        }
        for (above, those) in done {
            if those.len() < FEWEST_TICKS {
                for one in those {
                    self.takes_in(one, Some(above), false);
                }
                continue;
            }
            let ticks = those.iter().filter_map(|it| {
                let (thread, listed, is) = self.is_finished(*it)?;
                self.is_there(thread.created_ms()).then(|| Tick {
                    thread,
                    title: listed.summary.title.clone(),
                    is,
                })
            });
            let ticks: Vec<_> = ticks.collect();
            let Some(first) = ticks.iter().map(|it| it.thread.created_ms()).min() else {
                continue;
            };
            self.all.push(Node {
                id: format!("{}/done", self.all[above].id),
                above: Some(above),
                kind: Kind::Done,
                title: "Done".to_owned(),
                is: Is::Done,
                ticks,
                from_ms: first,
                ..Node::default()
            });
        }
    }
}

fn shown(seen: &Seen, all: Vec<Node>) -> Vec<Node> {
    let mut below = vec![vec![]; all.len()];
    let mut tops = vec![];
    for (at, node) in all.iter().enumerate() {
        match node.above {
            Some(above) => below[above].push(at),
            None => tops.push(at),
        }
    }
    let mut urgent = vec![Leads::Nowhere; all.len()];
    let mut is_open = vec![false; all.len()];
    let mut is_busy = vec![false; all.len()];
    for (at, node) in all.iter().enumerate().rev() {
        let its = below[at].iter();
        urgent[at] = its.clone().map(|it| urgent[*it]).fold(
            match node.is {
                Is::Asks => Leads::ToYou,
                Is::Failed => Leads::ToAFailure,
                Is::Going => Leads::ToWork,
                _ => Leads::Nowhere,
            },
            Leads::max,
        );
        is_open[at] = node.is.is_open() || its.clone().any(|it| is_open[*it]);
        is_busy[at] = node.is.is_busy() || its.clone().any(|it| is_busy[*it]);
    }
    let is_there = |at: &usize| !seen.only_what_runs || is_busy[*at];
    let mut all: Vec<_> = all.into_iter().map(Some).collect();
    let mut shown: Vec<Node> = vec![];
    let mut next: Vec<_> = tops.iter().rev().map(|at| (*at, None)).collect();
    next.retain(|(at, _)| is_there(at));
    while let Some((at, above)) = next.pop() {
        let mut node = all[at].take().expect("each has one place");
        let its: Vec<_> = below[at].iter().copied().filter(is_there).collect();
        let starts_open = above.is_none() || node.is_folded == Some(false) || is_open[at];
        let kept = seen.folds.get(&node.id).copied();
        let is_folded = kept.unwrap_or(!starts_open);
        node.above = above;
        node.is_folded = (!its.is_empty()).then_some(is_folded);
        node.leads = urgent[at];
        if node.is_folded == Some(true) {
            let hidden = its.iter().map(|it| urgent[*it]).max();
            node.hides = match hidden.unwrap_or_default() {
                Leads::ToYou => Is::Asks,
                Leads::ToAFailure => Is::Failed,
                Leads::ToWork => Is::Going,
                Leads::Nowhere => Is::Plain,
            };
        } else {
            let at = shown.len();
            next.extend(its.iter().rev().map(|it| (*it, Some(at))));
        }
        shown.push(node);
    }
    shown
}

#[cfg(test)]
mod tests;
