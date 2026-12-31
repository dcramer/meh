mod command;
mod format;
#[cfg(test)]
pub(super) mod tests;
mod tokens;

use super::span::{
    CACHE_WRITTEN, COST, Kind, Link, ROOT, Said, Span, SpanId, Trace, USAGE_OF, first_turn_of,
    span_of, trace_of,
};
use super::vcs::repository;
use command::{Commands, commands_in};
use format::{arguments, output, parts, result, tool_call};
use meh_link::api::usage::TurnUsed;
use meh_proto::{
    content::Block,
    event::{
        Blocked, CheckedOut, CutOff, Event, EventKind, Response, Sender, Step, StepKind,
        StepStatus, TurnEnd, Usage,
    },
    id::{MessageId, QuestionId, ThreadId},
    usage_totals::UsageTotals,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
pub(super) use tokens::told_by_response;
use tokens::{cost_of, is_credible, knows_what_each_model_cost, left_over, only_model, which};

const MODEL: &str = "gen_ai.response.model";
const EFFORT: &str = "gen_ai.request.reasoning.level";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct About {
    pub(super) used: TurnUsed,
    pub(super) agent: &'static str,
    pub(super) provider: &'static str,
    pub(super) project: Option<String>,
    pub(super) title: String,
    pub(super) user_id: Option<String>,
    pub(super) user_name: Option<String>,
}

#[derive(Default)]
pub(super) struct Queued {
    messages: HashMap<MessageId, Vec<Block>>,
    answers: HashMap<QuestionId, String>,
}

pub(super) struct Turn {
    about: About,
    trace: Trace,
    root: SpanId,
    done: Vec<Span>,
    is_running: bool,
    queued: Queued,
    unheard: Vec<Value>,
    asked: Vec<Value>,
    said: Vec<Value>,
    chat: Option<Chat>,
    last_chat: Option<Chat>,
    chats: usize,
    tells_each_response: bool,
    told: Option<UsageTotals>,
    may_respond_since_ms: u64,
    meh_calls: Vec<(u64, Value)>,
    meh_tools: usize,
    tools: BTreeMap<String, Span>,
    subjects: BTreeMap<String, String>,
    scripts: BTreeMap<String, String>,
    helpers: BTreeMap<String, Helper>,
    links: Vec<Link>,
    why: Option<String>,
    blocked: Vec<Blocked>,
    first_ms: u64,
    last_ms: u64,
    began_at: Option<u64>,
    begins_at: Option<CheckedOut>,
    ends_at: Option<CheckedOut>,
}

struct Chat {
    span: Span,
    input: Vec<Value>,
    parts: Vec<Value>,
    was_cut_off: bool,
}

struct Helper {
    start_ms: u64,
    end_ms: u64,
    parent: SpanId,
    about: Option<String>,
}

fn as_heard(answer: &str, from: Option<&Sender>) -> String {
    from.map_or_else(|| answer.to_owned(), |from| from.introduces(answer))
}

impl Queued {
    pub(super) fn hears(&mut self, event: &Event) {
        match &event.kind {
            EventKind::UserMessage { id, content, .. }
            | EventKind::MessageEdited { id, content } => {
                self.messages.insert(*id, content.clone());
            }
            EventKind::Answered {
                id, answer, from, ..
            } => {
                self.answers.insert(*id, as_heard(answer, from.as_ref()));
            }
            _ => {}
        }
    }

    pub(super) fn lacks(&self, event: &Event) -> bool {
        let EventKind::Delivered { messages, answers } = &event.kind else {
            return false;
        };
        messages.iter().any(|id| !self.messages.contains_key(id))
            || answers.iter().any(|id| !self.answers.contains_key(id))
    }

    pub(super) fn is_older(&mut self, older: Self) {
        for (id, content) in older.messages {
            self.messages.entry(id).or_insert(content);
        }
        for (id, answer) in older.answers {
            self.answers.entry(id).or_insert(answer);
        }
    }
}

impl Turn {
    pub(super) fn new(about: About, first_seq: u64, told: Option<UsageTotals>) -> Self {
        let trace = trace_of(about.used.thread, first_seq);
        Self {
            root: span_of(&trace, ROOT),
            trace,
            done: vec![],
            is_running: false,
            queued: Queued::default(),
            unheard: vec![],
            asked: vec![],
            said: vec![],
            chat: None,
            last_chat: None,
            chats: 0,
            tells_each_response: told.is_some(),
            told: told.filter(|told| is_credible(&about.used, told)),
            may_respond_since_ms: about.used.began_ms,
            meh_calls: vec![],
            meh_tools: 0,
            tools: BTreeMap::new(),
            subjects: BTreeMap::new(),
            scripts: BTreeMap::new(),
            helpers: BTreeMap::new(),
            links: vec![],
            why: None,
            blocked: vec![],
            first_ms: about.used.began_ms,
            last_ms: about.used.began_ms,
            began_at: None,
            begins_at: None,
            ends_at: None,
            about,
        }
    }

    pub(super) fn queued(&mut self) -> &mut Queued {
        &mut self.queued
    }

    pub(super) fn done(&mut self) -> Vec<Span> {
        std::mem::take(&mut self.done)
    }

    pub(super) fn saw(&mut self, event: &Event) {
        let at_ms = event.at_ms;
        self.queued.hears(event);
        if event.kind == EventKind::TurnStarted {
            self.began_at.get_or_insert(event.seq);
        }
        match &event.kind {
            EventKind::TurnStarted | EventKind::Resumed => self.runs(at_ms),
            EventKind::UserMessage {
                content,
                queued: false,
                ..
            } => self.hears(&[parts(content)], at_ms),
            EventKind::Answered {
                answer,
                queued: false,
                from,
                ..
            } => {
                let answer = as_heard(answer, from.as_ref());
                self.hears(&[parts(&[Block::text(answer)])], at_ms);
            }
            EventKind::Delivered { messages, answers } => {
                let queued = &self.queued;
                let messages = messages.iter().filter_map(|id| queued.messages.get(id));
                let messages = messages.map(|content| parts(content));
                let answers = answers.iter().filter_map(|id| queued.answers.get(id));
                let answers = answers.map(|answer| parts(&[Block::text(answer)]));
                let heard: Vec<_> = messages.chain(answers).collect();
                self.hears(&heard, at_ms);
            }
            EventKind::SubthreadFinished { title, summary, .. } => {
                let text = format!("{title}\n\n{summary}");
                self.hears(&[parts(&[Block::text(text)])], at_ms);
            }
            EventKind::AgentMessage { content, .. } => self.says(content, at_ms),
            EventKind::Step(step) => self.step(step, at_ms),
            EventKind::Responded(response) => self.responded(response),
            EventKind::Blocked(blocked) => self.blocked.push(blocked.clone()),
            EventKind::Paused { cut_off, .. } => self.stops(
                match cut_off {
                    Some(CutOff::Agent) => "agent_stopped",
                    Some(CutOff::Meh | CutOff::Unknown) => "restarted",
                    None => "rate_limited",
                },
                at_ms,
            ),
            EventKind::TurnFinished { end, .. } => {
                if let TurnEnd::Failed { error } = end {
                    self.why = Some(error.clone());
                }
            }
            EventKind::CheckedOut(_) => return,
            kind => self.used_meh(kind, at_ms),
        }
        if self.is_running {
            self.last_ms = self.last_ms.max(at_ms);
        }
    }

    pub(super) fn was_between(&mut self, all: &[CheckedOut]) {
        let at = |seq: u64| all.iter().find(|found| found.at == seq).cloned();
        self.begins_at = self.began_at.and_then(at);
        self.ends_at = at(self.about.used.seq);
    }

    fn runs(&mut self, at_ms: u64) {
        if !self.is_running {
            self.is_running = true;
            self.first_ms = self.first_ms.min(at_ms);
        }
        self.may_respond(at_ms);
    }

    fn may_respond(&mut self, since_ms: u64) {
        self.may_respond_since_ms = since_ms;
        if !self.tells_each_response {
            self.chat(since_ms);
        }
    }

    fn responded(&mut self, response: &Response) {
        let (began_ms, ended_ms) = (response.began_ms, response.ended_ms);
        let usage = response.usage.filter(|_| self.told.is_some());
        let counted_in_the_rest = knows_what_each_model_cost(&self.about.used).then_some(0.0);
        let only = only_model(&self.about.used).filter(|_| response.helper.is_none());
        let model = response.model.clone().or_else(|| only.map(str::to_owned));
        let tells = |span: &mut Span| {
            (span.start_ms, span.end_ms) = (began_ms, ended_ms.max(began_ms));
            span.says_if(MODEL, model);
            let first = response.first_chunk_ms;
            let first = first.map(|ms| Said::Amount(ms as f64 / 1000.0));
            span.says_if("gen_ai.response.time_to_first_chunk", first);
            if let Some(usage) = usage {
                counted(span, &usage);
                if cost_of(&usage).is_none() {
                    span.says_if(COST, counted_in_the_rest);
                }
                span.says(USAGE_OF, "response");
            }
        };
        self.first_ms = self.first_ms.min(began_ms);
        if let Some(of) = &response.helper {
            self.helper(of, began_ms);
            let parent = self.helper(of, ended_ms);
            let mut span = self.next_helper_chat(response.model.as_deref(), began_ms);
            span.parent = Some(parent);
            tells(&mut span);
            self.done.push(span);
            return;
        }
        self.gives_back_calls_before(began_ms);
        let calls = std::mem::take(&mut self.meh_calls);
        let chat = self.chat(began_ms);
        let calls = calls.into_iter().map(|(_, call)| call);
        chat.parts.splice(..0, calls);
        chat.was_cut_off = response.cut_off;
        tells(&mut chat.span);
        self.ends_chat(ended_ms.max(began_ms));
        self.may_respond_since_ms = ended_ms;
    }

    fn says_what_blocked_it(&mut self, span: &mut Span) {
        let has_failed = self.about.used.end == meh_link::api::usage::Ended::Failed;
        let mut all = std::mem::take(&mut self.blocked);
        all.sort_by_key(|it| it.went_on_with.is_none() == has_failed);
        let Some(blocked) = all.pop() else {
            return;
        };
        let outcome = match &blocked.went_on_with {
            Some(_) => "switched",
            None if has_failed => "stopped",
            None => "went_on",
        };
        let chosen = has_failed.then(|| self.about.used.choice.model.clone());
        span.says("meh.blocked.outcome", outcome);
        span.says_if("meh.blocked.category", blocked.category);
        span.says_if("meh.blocked.model", blocked.model.or(chosen));
        span.says_if("meh.blocked.went_on_with", blocked.went_on_with);
    }

    fn gives_back_calls_before(&mut self, began_ms: u64) {
        let Some(last) = &mut self.last_chat else {
            return;
        };
        let calls = std::mem::take(&mut self.meh_calls).into_iter();
        let (its, later): (Vec<_>, Vec<_>) = calls.partition(|(at_ms, _)| *at_ms < began_ms);
        last.parts.extend(its.into_iter().map(|(_, call)| call));
        self.meh_calls = later;
    }

    fn hears(&mut self, heard: &[Vec<Value>], at_ms: u64) {
        let said = |parts: &Vec<Value>| json!({"role": "user", "parts": parts});
        self.unheard.extend(heard.iter().map(said));
        if self.is_running && !self.is_using_a_tool() && !self.tells_each_response {
            if self.chat.as_ref().is_some_and(|it| !it.parts.is_empty()) {
                self.ends_chat(at_ms);
            }
            self.chat(at_ms);
        }
    }

    fn says(&mut self, content: &[Block], at_ms: u64) {
        let said = parts(content);
        self.chat(at_ms).parts.extend(said.iter().cloned());
        self.said = said;
    }

    fn is_using_a_tool(&self) -> bool {
        let of_its_own = |span: &Span| span.parent == Some(self.root);
        self.tools.values().any(of_its_own)
    }

    fn span(&self, key: &str, what: &'static str, of: &str, start_ms: u64) -> Span {
        let About {
            used,
            agent,
            provider,
            project,
            user_id,
            ..
        } = &self.about;
        let mut span = Span {
            trace: self.trace,
            id: span_of(&self.trace, key),
            parent: Some(self.root),
            name: format!("{what} {of}").trim_end().to_owned(),
            kind: match what {
                "chat" => Kind::Client,
                _ => Kind::Internal,
            },
            start_ms,
            end_ms: start_ms,
            about: vec![
                ("gen_ai.operation.name", what.into()),
                ("gen_ai.provider.name", (*provider).into()),
                ("gen_ai.agent.name", (*agent).into()),
                ("gen_ai.conversation.id", used.thread.to_string().into()),
            ],
            failed: None,
            links: vec![],
        };
        span.says_if("meh.project", project.clone());
        span.says_if("user.id", user_id.clone());
        span
    }

    fn chat(&mut self, at_ms: u64) -> &mut Chat {
        if self.chat.is_none() {
            let since_ms = match self.tells_each_response {
                true => self.may_respond_since_ms,
                false => at_ms,
            };
            self.chat = Some(Chat {
                span: self.next_chat(since_ms),
                input: vec![],
                parts: vec![],
                was_cut_off: false,
            });
        }
        let heard = std::mem::take(&mut self.unheard);
        self.asked.extend(heard.iter().cloned());
        let chat = self.chat.as_mut().expect("it was just put there");
        chat.input.extend(heard);
        chat
    }

    fn next_chat(&mut self, at_ms: u64) -> Span {
        let model = self.about.used.choice.model.clone();
        let effort = self.about.used.choice.effort.clone();
        let mut span = self.span(&format!("chat {}", self.chats), "chat", &model, at_ms);
        span.says("gen_ai.request.model", model);
        span.says_if(EFFORT, effort);
        self.chats += 1;
        span
    }

    fn next_helper_chat(&mut self, model: Option<&str>, at_ms: u64) -> Span {
        let of = model.unwrap_or_default();
        let span = self.span(&format!("chat {}", self.chats), "chat", of, at_ms);
        self.chats += 1;
        span
    }

    fn ends_chat(&mut self, at_ms: u64) {
        if let Some(mut chat) = self.chat.take() {
            chat.span.end_ms = at_ms;
            self.lets_go_of_the_last_chat();
            self.last_chat = Some(chat);
        }
    }

    fn lets_go_of_the_last_chat(&mut self) {
        if let Some(chat) = self.last_chat.take() {
            self.done.push(chat.finished());
        }
    }

    fn calls(&mut self, id: &str, name: &str, arguments: &Value, at_ms: u64) {
        if self.chat.is_none() && self.last_chat.is_none() {
            self.chat(at_ms);
        }
        if let Some(chat) = self.chat.as_mut().or(self.last_chat.as_mut()) {
            chat.parts.push(tool_call(id, name, arguments));
        }
    }

    fn helper(&mut self, of: &str, at_ms: u64) -> SpanId {
        let key = format!("helper {of}");
        let id = span_of(&self.trace, &key);
        let about = self.subjects.get(of).cloned();
        let parent = match about {
            Some(_) => span_of(&self.trace, &format!("tool {of}")),
            None => self.root,
        };
        let helper = self.helpers.entry(of.to_owned()).or_insert(Helper {
            start_ms: at_ms,
            end_ms: at_ms,
            parent,
            about,
        });
        helper.start_ms = helper.start_ms.min(at_ms);
        helper.end_ms = helper.end_ms.max(at_ms);
        id
    }

    fn step(&mut self, step: &Step, at_ms: u64) {
        let parent = step.helper.as_deref().map(|of| self.helper(of, at_ms));
        if !self.subjects.contains_key(&step.id) {
            self.subjects.insert(step.id.clone(), step.subject.clone());
            let name = step.tool_name().to_owned();
            let mut span = self.span(&format!("tool {}", step.id), "execute_tool", &name, at_ms);
            span.parent = Some(parent.unwrap_or(self.root));
            span.says("gen_ai.tool.name", name.as_str());
            span.says("gen_ai.tool.call.id", step.id.as_str());
            span.says("gen_ai.tool.type", "function");
            if parent.is_none() && self.tells_each_response {
                let call = tool_call(&step.id, &name, &arguments(step));
                self.chat(at_ms).parts.push(call);
            } else if parent.is_none() {
                self.calls(&step.id, &name, &arguments(step), at_ms);
                self.ends_chat(at_ms);
            }
            self.tools.insert(step.id.clone(), span);
        }
        let is_cut = step.brief.is_some_and(|brief| brief.is_cut);
        if step.kind == StepKind::Run && !is_cut {
            self.scripts.insert(step.id.clone(), step.subject.clone());
        }
        if step.status == StepStatus::Running {
            return;
        }
        let Some(mut span) = self.tools.remove(&step.id) else {
            return;
        };
        self.tool_ends(&step.id, &mut span, at_ms);
        span.says("gen_ai.tool.call.arguments", arguments(step));
        span.says_if("gen_ai.tool.call.result", result(step));
        if step.status == StepStatus::Failed {
            span.fails("tool_failed", None);
        }
        self.done.push(span);
        if parent.is_none() && self.is_running && !self.is_using_a_tool() {
            self.may_respond(at_ms);
        }
    }

    fn tool_ends(&mut self, id: &str, span: &mut Span, at_ms: u64) {
        span.end_ms = at_ms;
        let script = self.scripts.remove(id).unwrap_or_default();
        let Commands { each, count } = commands_in(&script);
        let Some(first) = each.first() else {
            return;
        };
        span.says("process.executable.name", first.program.as_str());
        span.says("meh.command", first.name.as_str());
        let all: Vec<_> = each.iter().map(|ran| ran.name.as_str()).collect();
        span.says("meh.commands", json!(all));
        span.says_if("meh.commands.count", count);
    }

    fn used_meh(&mut self, kind: &EventKind, at_ms: u64) {
        let Some((name, arguments, thread)) = format::meh_tool(kind) else {
            return;
        };
        let link = thread.map(first_turn_of);
        if !self.is_running {
            self.links.extend(link);
            return;
        }
        let id = format!("meh-{}", self.meh_tools);
        self.meh_tools += 1;
        if self.tells_each_response && self.chat.is_none() {
            self.meh_calls
                .push((at_ms, tool_call(&id, name, &arguments)));
        } else {
            self.calls(&id, name, &arguments, at_ms);
        }
        let mut span = self.span(&format!("tool {id}"), "execute_tool", name, at_ms);
        span.says("gen_ai.tool.name", name);
        span.says("gen_ai.tool.call.id", id);
        span.says("gen_ai.tool.type", "function");
        span.says("gen_ai.tool.call.arguments", arguments);
        span.links.extend(link);
        self.done.push(span);
    }

    fn stops(&mut self, why: &'static str, at_ms: u64) {
        for (id, mut tool) in std::mem::take(&mut self.tools) {
            self.tool_ends(&id, &mut tool, at_ms);
            tool.fails(why, None);
            self.done.push(tool);
        }
        if let Some(chat) = &mut self.chat {
            chat.span.fails(why, None);
            self.ends_chat(at_ms);
        } else if let Some(last) = &mut self.last_chat
            && std::mem::take(&mut last.was_cut_off)
        {
            last.span.fails(why, None);
        }
        self.is_running = false;
    }

    pub(super) fn ends(mut self) -> Vec<Span> {
        use meh_link::api::usage::Ended;
        let ended_ms = self.about.used.ended_ms.max(self.last_ms);
        let error = match self.about.used.end {
            Ended::Finished => None,
            Ended::Interrupted => Some("cancelled"),
            Ended::Failed => Some("agent_failed"),
        };
        match error {
            Some(error) => self.stops(error, ended_ms),
            None => {
                for (id, mut tool) in std::mem::take(&mut self.tools) {
                    self.tool_ends(&id, &mut tool, ended_ms);
                    self.done.push(tool);
                }
                self.ends_chat(ended_ms);
            }
        }
        if self.last_chat.is_none() {
            self.chat(ended_ms);
            self.ends_chat(ended_ms);
        }
        self.gives_back_calls_before(u64::MAX);
        self.counts(ended_ms);
        self.lets_go_of_the_last_chat();
        for (of, helper) in std::mem::take(&mut self.helpers) {
            let key = format!("helper {of}");
            let mut span = self.span(&key, "invoke_agent", self.about.agent, helper.start_ms);
            (span.parent, span.end_ms) = (Some(helper.parent), helper.end_ms);
            span.says_if("gen_ai.agent.description", helper.about);
            self.done.push(span);
        }
        let root = self.root_span(error, ended_ms);
        self.done.push(root);
        self.done
    }

    fn counts(&mut self, ended_ms: u64) {
        let chosen = self.about.used.choice.model.clone();
        let effort = self.about.used.choice.effort.clone();
        let mut models = left_over(&self.about.used, self.told.as_ref());
        let is_chosen = |model: &Option<String>| model.as_ref() == Some(&chosen);
        models.sort_by_key(|(model, usage)| (!is_chosen(model), u64::MAX - usage.total()));
        let of_the_last = self.whose_is_the_last_chat(&models);
        let is_the_rest = self.tells_each_response.then_some("rest");
        for (at, (model, usage)) in models.into_iter().enumerate() {
            if of_the_last == Some(at) {
                let last = self.last_chat.as_mut().expect("there is always one");
                let model = model.filter(|_| last.span.said(MODEL).is_none());
                last.span.says_if(MODEL, model);
                counted(&mut last.span, &usage);
                last.span.says_if(USAGE_OF, is_the_rest);
                continue;
            }
            let asked = model.clone().unwrap_or_else(|| chosen.clone());
            let key = format!("chat with {}", model.as_deref().unwrap_or_default());
            let mut span = self.span(&key, "chat", &asked, self.first_ms);
            span.end_ms = ended_ms;
            span.says("gen_ai.request.model", asked);
            span.says_if(EFFORT, effort.clone());
            span.says_if(MODEL, model);
            counted(&mut span, &usage);
            span.says_if(USAGE_OF, is_the_rest);
            self.done.push(span);
        }
    }

    fn whose_is_the_last_chat(&self, models: &[(Option<String>, Usage)]) -> Option<usize> {
        if self.told.is_some() {
            return None;
        }
        let last = self.last_chat.as_ref()?;
        match last.span.said(MODEL) {
            Some(Said::Text(said)) => which(models.iter().map(|(it, _)| it.as_deref()), said),
            _ => (!models.is_empty()).then_some(0),
        }
    }

    fn says_what_was_checked_out(&mut self, span: &mut Span) {
        let (begins_at, ends_at) = (self.begins_at.take(), self.ends_at.take());
        let commit = |at: &Option<CheckedOut>| at.as_ref().map(|at| at.commit.clone());
        span.says_if("vcs.ref.base.revision", commit(&begins_at));
        span.says_if("vcs.ref.head.revision", commit(&ends_at));
        let (branch, address) = ends_at
            .or(begins_at)
            .map(|at| (at.branch, at.repository))
            .unwrap_or_default();
        if let Some(branch) = branch {
            span.says("vcs.ref.head.name", branch);
            span.says("vcs.ref.head.type", "branch");
        }
        if let Some(repository) = address.as_deref().and_then(repository) {
            span.says("vcs.repository.url.full", repository.url);
            span.says("vcs.repository.name", repository.name);
            span.says_if("vcs.owner.name", repository.owner);
            span.says_if("vcs.provider.name", repository.provider);
        }
        let change = self.about.used.pull_request;
        span.says_if("vcs.change.id", change.map(|number| number.to_string()));
    }

    fn root_span(&mut self, error: Option<&'static str>, ended_ms: u64) -> Span {
        let About {
            used,
            agent,
            title,
            user_name,
            ..
        } = self.about.clone();
        let mut span = self.span(ROOT, "invoke_agent", agent, self.first_ms);
        (span.parent, span.end_ms) = (None, ended_ms);
        span.says_if("user.name", user_name);
        span.says("gen_ai.request.model", used.choice.model);
        span.says_if(EFFORT, used.choice.effort);
        span.says("gen_ai.agent.invocation.root", Said::Is(true));
        span.says("meh.thread.title", title);
        self.says_what_was_checked_out(&mut span);
        self.says_what_blocked_it(&mut span);
        let parent = used.parent.as_ref().map(ThreadId::to_string);
        span.says_if("meh.thread.parent", parent);
        counted(&mut span, &used.usage.all);
        let asked = std::mem::take(&mut self.asked);
        span.says_if("gen_ai.input.messages", some(asked));
        let said = std::mem::take(&mut self.said);
        let said = (!said.is_empty()).then(|| json!([output(&said, finish(error, &said))]));
        span.says_if("gen_ai.output.messages", said);
        if let Some(error) = error {
            span.fails(error, self.why.take());
        }
        span.links = std::mem::take(&mut self.links);
        span
    }
}

impl Chat {
    fn finished(self) -> Span {
        let Self {
            mut span,
            input,
            parts,
            ..
        } = self;
        span.says_if("gen_ai.input.messages", some(input));
        let error = span.failed.as_ref().map(|failed| failed.is);
        let said = (!parts.is_empty()).then(|| json!([output(&parts, finish(error, &parts))]));
        span.says_if("gen_ai.output.messages", said);
        span
    }
}

fn some(messages: Vec<Value>) -> Option<Value> {
    (!messages.is_empty()).then_some(Value::Array(messages))
}

fn finish(error: Option<&str>, parts: &[Value]) -> &'static str {
    let calls = parts.last().is_some_and(|last| last["type"] == "tool_call");
    match (error, calls) {
        (Some(_), _) => "error",
        (None, true) => "tool_call",
        (None, false) => "stop",
    }
}

fn counted(span: &mut Span, usage: &Usage) {
    let input = usage.input + usage.cache_read + usage.cache_write;
    for (name, tokens) in [
        ("gen_ai.usage.input_tokens", input),
        ("gen_ai.usage.output_tokens", usage.output),
        ("gen_ai.usage.cache_read.input_tokens", usage.cache_read),
        (CACHE_WRITTEN, usage.cache_write),
    ] {
        if tokens > 0 {
            span.says(name, tokens);
        }
    }
    span.says_if(COST, cost_of(usage));
}
