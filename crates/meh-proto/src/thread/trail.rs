use crate::{
    event::{
        BackgroundTask, Event, EventKind, FileChange, PlanItem, PlanStatus, Step, StepKind,
        StepStatus, TurnEnd,
    },
    gist,
    id::{MessageId, QuestionId, SecretRequestId},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const ASKS: usize = 200;
const PARTS_AND_HELPERS: usize = 400;
const STEPS: usize = 12;
const STEPS_OF_A_HELPER: usize = 6;
const STEPS_IN_ALL: usize = 150;
const FILES: usize = 6;
const SPANS: usize = 48;
const UNHEARD: usize = 40;
const A_MOMENT_MS: u64 = 30_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trail {
    pub seq: u64,
    pub made_by: u32,
    #[serde(skip_serializing_if = "is_none")]
    pub earlier: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<Ask>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<PlanItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(skip)]
    pub now: Now,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Now {
    is_running: bool,
    question: Option<QuestionId>,
    secret: Option<SecretRequestId>,
    unheard: BTreeMap<MessageId, String>,
    behind: Vec<BackgroundTask>,
    says: Option<String>,
    is_new: bool,
    was_asked: bool,
    turn: Option<Turn>,
}

impl Now {
    fn asks_nothing(&mut self) {
        (self.question, self.secret) = (None, None);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Turn {
    seq: u64,
    at_ms: u64,
    waiting: Vec<MessageId>,
    last_ended_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub id: u64,
    pub text: String,
    pub from_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub id: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub what: String,
    pub from_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
    #[serde(skip_serializing_if = "is_none")]
    pub earlier: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Did>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<Helper>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "typescript",
    derive(ts_rs::TS),
    ts(rename = "WorkedStep", optional_fields)
)]
pub struct Did {
    pub id: String,
    pub kind: StepKind,
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Helper {
    pub id: String,
    pub what: String,
    pub from_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(skip_serializing_if = "is_none")]
    pub earlier: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Did>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Spent {
    Working,
    #[serde(other)]
    Asking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(optional_fields))]
pub struct Span {
    pub is: Spent,
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_none(many: &u32) -> bool {
    *many == 0
}

impl Did {
    fn starts(step: &Step, at_ms: u64) -> Self {
        Self {
            id: step.id.clone(),
            kind: step.kind,
            what: gist::subject(step).unwrap_or_default(),
            about: step.about.as_deref().and_then(gist::line),
            from_ms: at_ms,
            to_ms: None,
            failed: false,
            result: None,
        }
    }

    fn is_now(&mut self, step: &Step, at_ms: u64) {
        if step.status == StepStatus::Running {
            return;
        }
        self.to_ms = Some(at_ms);
        self.failed = step.status == StepStatus::Failed;
        self.result = gist::result(step);
    }
}

impl Helper {
    pub fn is_going(&self) -> bool {
        self.to_ms.is_none() || self.steps.iter().any(|did| did.to_ms.is_none())
    }
}

impl Part {
    fn sees_more_of(&mut self, step: &Step, at_ms: u64) -> bool {
        let is_it = |did: &&mut Did| did.id == step.id;
        let of_helpers = self.helpers.iter_mut().flat_map(|it| &mut it.steps);
        let Some(did) = self.steps.iter_mut().chain(of_helpers).find(is_it) else {
            return false;
        };
        did.is_now(step, at_ms);
        changes(&mut self.files, &step.files);
        true
    }

    pub fn is_going(&self) -> bool {
        let is_open = |did: &Did| did.to_ms.is_none();
        self.steps.iter().any(is_open) || self.helpers.iter().any(Helper::is_going)
    }

    pub fn goes_on(&mut self, with: &Self) {
        self.to_ms = with.to_ms;
        self.earlier += with.earlier;
        self.steps.extend_from_slice(&with.steps);
        self.helpers.extend_from_slice(&with.helpers);
        changes(&mut self.files, &with.files);
    }

    fn ends(&mut self, at_ms: u64) {
        self.to_ms.get_or_insert(at_ms);
        for did in &mut self.steps {
            did.to_ms.get_or_insert(at_ms);
        }
    }
}

impl Trail {
    pub const MADE_BY: u32 = 2;

    pub fn is_whole(&self, seq: u64) -> bool {
        self.seq >= seq && self.made_by >= Self::MADE_BY
    }

    pub fn saw(&mut self, event: &Event) {
        let at_ms = event.at_ms;
        (self.seq, self.made_by) = (event.seq, Self::MADE_BY);
        match &event.kind {
            EventKind::UserMessage {
                id,
                content,
                device,
                queued,
                ..
            } => {
                let text = gist::asked(content);
                if device.is_some() && !queued {
                    self.now.asks_nothing();
                }
                if *queued {
                    self.now.unheard.insert(*id, text);
                    while self.now.unheard.len() > UNHEARD {
                        self.now.unheard.pop_first();
                    }
                } else {
                    self.asks_for(event.seq, text, at_ms);
                }
            }
            EventKind::MessageEdited { id, content } => {
                if let Some(text) = self.now.unheard.get_mut(id) {
                    *text = gist::asked(content);
                }
            }
            EventKind::MessageRemoved { id } => drop(self.now.unheard.remove(id)),
            EventKind::Delivered { messages, .. } => {
                let unheard = &mut self.now.unheard;
                let heard = messages.iter().filter_map(|id| unheard.remove(id));
                let mut heard: Vec<_> = heard.collect();
                if !heard.is_empty() {
                    heard.retain(|text| !text.is_empty());
                    let turn = self.now.turn.take();
                    self.asks_for(event.seq, heard.join("\n"), at_ms);
                    let began = |turn: &Turn| messages.iter().any(|id| turn.waiting.contains(id));
                    if let Some(turn) = turn.filter(began) {
                        self.takes_over(&turn);
                    }
                }
            }
            EventKind::TurnStarted => {
                self.now.is_running = true;
                self.now.says = None;
                self.now.is_new = true;
                self.now.turn = (!self.now.was_asked).then(|| Turn {
                    seq: event.seq,
                    at_ms,
                    waiting: self.now.unheard.keys().copied().collect(),
                    last_ended_ms: self.asks.last().and_then(|ask| ask.to_ms),
                });
                self.answer = None;
            }
            EventKind::AgentMessage { content, .. } => {
                self.answer = gist::said(content);
                self.ask(event.seq, at_ms).to_ms = None;
                self.now.says = gist::opens_with(content);
                self.now.is_new = true;
            }
            EventKind::Plan { items } => self.plan.clone_from(items),
            EventKind::Step(step) => self.saw_step(step, event.seq, at_ms),
            EventKind::Background { tasks } => {
                self.now.behind.clone_from(tasks);
                if !self.now.is_running {
                    self.stops(at_ms);
                }
            }
            EventKind::SubthreadStarted { .. } => {
                self.part(event.seq, at_ms);
            }
            EventKind::Asked { id, .. } => {
                (self.now.question, self.now.secret) = (Some(*id), None);
            }
            EventKind::Answered { id, .. } | EventKind::QuestionWithdrawn { id, .. }
                if self.now.question == Some(*id) =>
            {
                self.now.question = None;
            }
            EventKind::SecretAsked(request) => {
                (self.now.question, self.now.secret) = (None, Some(request.id));
            }
            EventKind::SecretGiven { id, .. }
            | EventKind::SecretDeclined { id, .. }
            | EventKind::SecretWithdrawn { id, .. }
                if self.now.secret == Some(*id) =>
            {
                self.now.secret = None;
            }
            EventKind::TurnFinished { end, goes_on, .. } => {
                self.now.is_running = *goes_on;
                (self.now.was_asked, self.now.turn) = (false, None);
                if *end != TurnEnd::Finished {
                    self.now.asks_nothing();
                }
                self.stops(at_ms);
                if let Some(ask) = self.asks.last_mut() {
                    ask.failed = matches!(end, TurnEnd::Failed { .. });
                }
            }
            EventKind::Paused { .. } | EventKind::SignInNeeded { .. } => {
                self.now.is_running = false;
                self.stops(at_ms);
            }
            EventKind::Resumed => self.now.is_running = true,
            EventKind::Archived { .. } => {
                self.now.is_running = false;
                self.now.asks_nothing();
                self.now.behind.clear();
                self.stops(at_ms);
            }
            _ => {}
        }
        self.spends(at_ms);
        self.lets_old_parts_go();
        self.lets_old_steps_go();
    }

    fn takes_over(&mut self, turn: &Turn) {
        let [.., last, now] = &mut self.asks[..] else {
            return;
        };
        let since = last.parts.partition_point(|part| part.id < turn.seq);
        now.parts = last.parts.split_off(since);
        now.from_ms = turn.at_ms;
        last.to_ms = turn.last_ended_ms.or(Some(turn.at_ms));
    }

    fn asks_for(&mut self, id: u64, text: String, at_ms: u64) {
        self.now.was_asked = true;
        self.now.is_new = true;
        let Some(last) = self.asks.last_mut() else {
            return self.begins(id, text, at_ms);
        };
        if last.parts.is_empty() && last.text.is_empty() {
            last.text = text;
            return;
        }
        last.to_ms.get_or_insert(at_ms);
        for part in last.parts.iter_mut().filter(|part| !part.is_going()) {
            part.to_ms.get_or_insert(at_ms);
        }
        self.begins(id, text, at_ms);
    }

    fn begins(&mut self, id: u64, text: String, at_ms: u64) {
        self.asks.push(Ask {
            id,
            text,
            from_ms: at_ms,
            ..Ask::default()
        });
        keep_the_last(&mut self.asks, ASKS, |_| true);
    }

    fn ask(&mut self, seq: u64, at_ms: u64) -> &mut Ask {
        if self.asks.is_empty() {
            self.begins(seq, String::new(), at_ms);
        }
        let last = self.asks.len() - 1;
        &mut self.asks[last]
    }

    fn part(&mut self, seq: u64, at_ms: u64) -> &mut Part {
        let doing = self.plan.iter().find(|it| it.status == PlanStatus::Doing);
        let doing = doing.and_then(|it| gist::line(&it.text));
        let is_new = std::mem::take(&mut self.now.is_new);
        let says = self.now.says.clone().unwrap_or_default();
        let ask = self.ask(seq, at_ms);
        ask.to_ms = None;
        let known = match &doing {
            Some(doing) => ask.parts.iter().rposition(|part| part.what == *doing),
            None => ask.parts.len().checked_sub(1).filter(|_| !is_new),
        };
        let at = known.unwrap_or_else(|| {
            ask.parts.push(Part {
                id: seq,
                what: doing.unwrap_or(says),
                from_ms: at_ms,
                ..Part::default()
            });
            ask.parts.len() - 1
        });
        let id = ask.parts[at].id;
        for part in &mut ask.parts {
            match part.id == id {
                true => part.to_ms = None,
                false => drop(part.to_ms.get_or_insert(at_ms)),
            }
        }
        &mut ask.parts[at]
    }

    fn saw_step(&mut self, step: &Step, seq: u64, at_ms: u64) {
        if let Some(helper) = self.helpers_mut().find(|it| it.id == step.id) {
            if step.status != StepStatus::Running {
                helper.to_ms = Some(at_ms);
                helper.failed = step.status == StepStatus::Failed;
                helper.found = gist::opens_with(&step.result);
            }
            return;
        }
        let mut parts = self.asks.iter_mut().rev().flat_map(|ask| &mut ask.parts);
        let is_known = parts.any(|part| part.sees_more_of(step, at_ms));
        if is_known {
            return;
        }
        let mut did = Did::starts(step, at_ms);
        did.is_now(step, at_ms);
        if let Some(of) = &step.helper {
            let helper = self.helper(of, seq, at_ms);
            helper.steps.push(did);
            helper.earlier += keep_the_last(&mut helper.steps, STEPS_OF_A_HELPER, is_over);
            return;
        }
        let part = self.part(seq, at_ms);
        changes(&mut part.files, &step.files);
        part.steps.push(did);
        part.earlier += keep_the_last(&mut part.steps, STEPS, is_over);
    }

    fn parts_mut(&mut self) -> impl Iterator<Item = &mut Part> {
        self.asks.iter_mut().rev().flat_map(|ask| &mut ask.parts)
    }

    fn helpers_mut(&mut self) -> impl Iterator<Item = &mut Helper> {
        self.parts_mut().flat_map(|part| &mut part.helpers)
    }

    fn helper(&mut self, of: &str, seq: u64, at_ms: u64) -> &mut Helper {
        let place = self.asks.iter().enumerate().rev().find_map(|(ask, its)| {
            its.parts.iter().enumerate().find_map(|(part, its)| {
                let is_it = |helper: &Helper| helper.id == of;
                let at = its.helpers.iter().position(is_it)?;
                Some((ask, part, at))
            })
        });
        if let Some((ask, part, at)) = place {
            return &mut self.asks[ask].parts[part].helpers[at];
        }
        let mut began = None;
        for part in self.parts_mut() {
            let of_helpers = part.helpers.iter_mut().map(|it| &mut it.steps);
            for steps in of_helpers.chain([&mut part.steps]) {
                if let Some(at) = steps.iter().position(|did| did.id == of) {
                    began = Some((steps.remove(at), part.id));
                    break;
                }
            }
            if began.is_some() {
                break;
            }
        }
        let (did, part) = began.unzip();
        let helper = Helper {
            id: of.to_owned(),
            what: did
                .as_ref()
                .map_or_else(String::new, |did| did.what.clone()),
            from_ms: did.as_ref().map_or(at_ms, |did| did.from_ms),
            to_ms: did.and_then(|did| did.to_ms),
            ..Helper::default()
        };
        let id = part.unwrap_or_else(|| self.part(seq, at_ms).id);
        let mut parts = self.asks.iter_mut().rev().flat_map(|ask| &mut ask.parts);
        let part = parts.find(|part| part.id == id);
        let part = part.expect("it was just there");
        part.helpers.push(helper);
        let last = part.helpers.len() - 1;
        &mut part.helpers[last]
    }

    fn stops(&mut self, at_ms: u64) {
        let behind = std::mem::take(&mut self.now.behind);
        let is_over = |helper: &&mut Helper| {
            let mut going = behind.iter().filter_map(|task| task.helper.as_ref());
            !going.any(|it| *it == helper.id)
        };
        for helper in self.helpers_mut().filter(is_over) {
            helper.to_ms.get_or_insert(at_ms);
            for did in &mut helper.steps {
                did.to_ms.get_or_insert(at_ms);
            }
        }
        for ask in &mut self.asks {
            ask.parts.iter_mut().for_each(|part| part.ends(at_ms));
            ask.to_ms.get_or_insert(at_ms);
        }
        self.now.behind = behind;
    }

    fn spends(&mut self, at_ms: u64) {
        let is_working = self.now.is_running || !self.now.behind.is_empty();
        let now = match self.now.question.is_some() || self.now.secret.is_some() {
            true => Some(Spent::Asking),
            false => is_working.then_some(Spent::Working),
        };
        let last = self.spans.last_mut();
        if let Some(open) = last.filter(|span| span.to_ms.is_none()) {
            if now == Some(open.is) {
                return;
            }
            open.to_ms = Some(at_ms);
        }
        let Some(is) = now else {
            return;
        };
        let was_a_moment_ago =
            |span: &&mut Span| span.to_ms.is_some_and(|to| at_ms < to + A_MOMENT_MS);
        let last = self.spans.last_mut().filter(|span| span.is == is);
        match last.filter(was_a_moment_ago) {
            Some(span) => span.to_ms = None,
            None => self.spans.push(Span {
                is,
                from_ms: at_ms,
                to_ms: None,
            }),
        }
        keep_the_last(&mut self.spans, SPANS, |_| true);
    }

    fn lets_old_parts_go(&mut self) {
        let its = |part: &Part| 1 + part.helpers.len();
        let all: usize = self.asks.iter().flat_map(|ask| &ask.parts).map(its).sum();
        let mut too_many = all.saturating_sub(PARTS_AND_HELPERS);
        for ask in &mut self.asks {
            if too_many == 0 {
                return;
            }
            let before = ask.parts.len();
            ask.parts.retain(|part| {
                let goes = too_many > 0 && !part.is_going();
                if goes {
                    too_many = too_many.saturating_sub(its(part));
                }
                !goes
            });
            self.earlier += (before - ask.parts.len()) as u32;
        }
    }

    fn lets_old_steps_go(&mut self) {
        let all: usize = self.asks.iter().flat_map(|ask| &ask.parts).map(kept).sum();
        let mut too_many = all.saturating_sub(STEPS_IN_ALL);
        for part in self.asks.iter_mut().flat_map(|ask| &mut ask.parts) {
            if too_many == 0 {
                return;
            }
            if part.is_going() {
                continue;
            }
            too_many = too_many.saturating_sub(kept(part));
            part.earlier += std::mem::take(&mut part.steps).len() as u32;
            for helper in &mut part.helpers {
                helper.earlier += std::mem::take(&mut helper.steps).len() as u32;
            }
        }
    }
}

fn kept(part: &Part) -> usize {
    let of_helpers = part.helpers.iter().map(|it| it.steps.len());
    part.steps.len() + of_helpers.sum::<usize>()
}

fn is_over(did: &Did) -> bool {
    did.to_ms.is_some()
}

fn changes(files: &mut Vec<FileChange>, more: &[FileChange]) {
    for file in more {
        let known = files.iter().position(|known| known.path == file.path);
        let mut file = file.clone();
        if let Some(at) = known {
            let known = files.remove(at);
            file.added = file.added.saturating_add(known.added);
            file.removed = file.removed.saturating_add(known.removed);
        }
        files.push(file);
    }
    keep_the_last(files, FILES, |_| true);
}

fn keep_the_last<T>(all: &mut Vec<T>, most: usize, may_go: impl Fn(&T) -> bool) -> u32 {
    let before = all.len();
    let mut too_many = before.saturating_sub(most);
    all.retain(|it| {
        let goes = too_many > 0 && may_go(it);
        too_many -= usize::from(goes);
        !goes
    });
    (before - all.len()) as u32
}

#[cfg(test)]
mod tests;
