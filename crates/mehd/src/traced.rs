use meh_proto::{
    content::Block,
    event::{CutOff, EventKind, ModelChoice, Step, StepKind, StepStatus, TurnEnd, Usage},
    id::ThreadId,
    profile::Harness,
};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Instant};
use tracing::{Span, field::Empty, info_span};

const LONGEST: usize = 16 * 1024;

#[derive(Default)]
pub struct Traced {
    turn: Option<Turn>,
    asked_by: Option<String>,
}

struct Turn {
    span: Span,
    began: Instant,
    agent: &'static str,
    provider: &'static str,
    thread: String,
    model: String,
    tools: HashMap<String, Tool>,
    chat: Option<Chat>,
    unheard: Option<String>,
    said: Option<String>,
}

struct Tool {
    span: Span,
    began: Instant,
    name: String,
    is_helpers: bool,
}

struct Chat {
    span: Span,
    has_answered: bool,
}

impl Traced {
    pub fn asked_by(&mut self, traceparent: Option<String>) {
        self.asked_by = traceparent.or(self.asked_by.take());
    }

    pub fn span(&self) -> Span {
        self.turn
            .as_ref()
            .map_or_else(Span::none, |turn| turn.span.clone())
    }

    pub fn here(&self) -> Option<String> {
        let turn = self.turn.as_ref()?;
        turn.span.in_scope(meh_telemetry::here)
    }

    pub fn begin(
        &mut self,
        thread: ThreadId,
        harness: Option<Harness>,
        choice: &ModelChoice,
        content: &[Block],
    ) {
        if self.turn.is_some() {
            return;
        }
        let (agent, provider) = harness.map_or(("", ""), |h| (h.name(), h.provider()));
        let conversation = meh_telemetry::conversation(thread.as_u128());
        let thread = thread.to_string();
        let asked_by = meh_telemetry::resume(self.asked_by.take().as_deref());
        let is_elsewhere = asked_by.split('-').next() != conversation.split('-').next();
        let asked_by = Some(asked_by).filter(|by| is_elsewhere && !by.is_empty());
        let begin = || {
            info_span!(
                parent: None,
                "invoke_agent",
                sentry.op = "gen_ai.invoke_agent",
                sentry.name = format!("invoke_agent {agent}").trim_end(),
                sentry.trace = conversation,
                sentry.previous_trace = asked_by,
                otel.kind = "client",
                otel.status_code = Empty,
                "error.type" = Empty,
                gen_ai.operation.name = "invoke_agent",
                gen_ai.provider.name = provider,
                gen_ai.agent.name = agent,
                gen_ai.conversation.id = thread,
                gen_ai.request.model = choice.model,
                meh.effort = choice.effort,
                gen_ai.usage.input_tokens = Empty,
                gen_ai.usage.output_tokens = Empty,
                gen_ai.usage.cache_read.input_tokens = Empty,
                gen_ai.usage.cache_creation.input_tokens = Empty,
                gen_ai.input.messages = Empty,
                gen_ai.output.messages = Empty,
            )
        };
        let span = meh_telemetry::apart(begin);
        if meh_telemetry::content() && !content.is_empty() {
            span.record("gen_ai.input.messages", message("user", &text(content)));
        }
        let mut turn = Turn {
            span,
            began: Instant::now(),
            agent,
            provider,
            thread,
            model: choice.model.clone(),
            tools: HashMap::new(),
            chat: None,
            unheard: None,
            said: None,
        };
        turn.told(content);
        self.turn = Some(turn);
    }

    pub fn leave(&mut self) {
        self.turn = None;
    }

    pub fn told(&mut self, content: &[Block]) {
        if let Some(turn) = &mut self.turn {
            turn.told(content);
        }
    }

    pub fn saw(&mut self, kind: &EventKind) {
        if let EventKind::TurnFinished { end, usage } = kind {
            if let Some(turn) = self.turn.take() {
                turn.finish(end, &usage.all);
            }
            return;
        }
        if let EventKind::Paused {
            cut_off: Some(by), ..
        } = kind
        {
            if let Some(turn) = self.turn.take() {
                turn.cut_off(*by);
            }
            return;
        }
        let Some(turn) = &mut self.turn else { return };
        match kind {
            EventKind::Step(step) => turn.step(step),
            EventKind::AgentMessage { content, .. } => turn.says(content),
            _ => {}
        }
    }
}

impl Turn {
    fn apart(&self, make: impl FnOnce(String) -> Span) -> Span {
        let here = self.span.in_scope(meh_telemetry::here);
        meh_telemetry::apart(|| make(meh_telemetry::resume(here.as_deref())))
    }

    fn told(&mut self, content: &[Block]) {
        if meh_telemetry::content() && !content.is_empty() {
            self.unheard = Some(text(content));
        }
        if !self.is_using_a_tool() {
            self.chat = None;
            self.chat();
        }
    }

    fn says(&mut self, content: &[Block]) {
        if self.chat.as_ref().is_some_and(|chat| chat.has_answered) {
            self.chat = None;
        }
        let chat = self.chat();
        chat.has_answered = true;
        if meh_telemetry::content() {
            let said = text(content);
            let message = message("assistant", &said);
            chat.span.record("gen_ai.output.messages", message);
            self.said = Some(said);
        }
    }

    fn is_using_a_tool(&self) -> bool {
        self.tools.values().any(|tool| !tool.is_helpers)
    }

    fn chat(&mut self) -> &mut Chat {
        let chat = self.chat.take().unwrap_or_else(|| {
            let span = self.apart(|turn| {
                info_span!(
                    parent: None,
                    "chat",
                    sentry.op = "gen_ai.chat",
                    sentry.name = format!("chat {}", self.model).trim_end(),
                    sentry.trace = turn,
                    otel.kind = "client",
                    otel.status_code = Empty,
                    "error.type" = Empty,
                    gen_ai.operation.name = "chat",
                    gen_ai.provider.name = self.provider,
                    gen_ai.agent.name = self.agent,
                    gen_ai.conversation.id = self.thread,
                    gen_ai.request.model = self.model,
                    gen_ai.usage.input_tokens = Empty,
                    gen_ai.usage.output_tokens = Empty,
                    gen_ai.usage.cache_read.input_tokens = Empty,
                    gen_ai.usage.cache_creation.input_tokens = Empty,
                    gen_ai.input.messages = Empty,
                    gen_ai.output.messages = Empty,
                )
            });
            if let Some(said) = self.unheard.take() {
                span.record("gen_ai.input.messages", message("user", &said));
            }
            Chat {
                span,
                has_answered: false,
            }
        });
        self.chat.insert(chat)
    }

    fn step(&mut self, step: &Step) {
        let name = step.tool.as_deref().unwrap_or(match step.kind {
            StepKind::Read => "read",
            StepKind::Edit => "edit",
            StepKind::Run => "run",
            StepKind::Search => "search",
            StepKind::Other => "other",
        });
        let is_helpers = step.helper.is_some();
        if !is_helpers {
            self.chat = None;
        }
        let tool = self.tools.remove(&step.id).unwrap_or_else(|| {
            let span = self.apart(|turn| {
                info_span!(
                    parent: None,
                    "execute_tool",
                    sentry.op = "gen_ai.execute_tool",
                    sentry.name = format!("execute_tool {name}"),
                    sentry.trace = turn,
                    otel.kind = "internal",
                    otel.status_code = Empty,
                    "error.type" = Empty,
                    gen_ai.operation.name = "execute_tool",
                    gen_ai.provider.name = self.provider,
                    gen_ai.agent.name = self.agent,
                    gen_ai.conversation.id = self.thread,
                    gen_ai.tool.name = name,
                    gen_ai.tool.call.id = step.id,
                    gen_ai.tool.type = "function",
                    gen_ai.tool.call.arguments = Empty,
                    gen_ai.tool.call.result = Empty,
                )
            });
            Tool {
                span,
                began: Instant::now(),
                name: name.to_owned(),
                is_helpers,
            }
        });
        if meh_telemetry::content() {
            tool.span
                .record("gen_ai.tool.call.arguments", step.subject.as_str());
        }
        if step.status == StepStatus::Running {
            self.tools.insert(step.id.clone(), tool);
            return;
        }
        if meh_telemetry::content() && !step.result.is_empty() {
            tool.span
                .record("gen_ai.tool.call.result", text(&step.result));
        }
        let error = (step.status == StepStatus::Failed).then_some("tool_failed");
        self.finish_tool(&tool, error);
        drop(tool);
        if !is_helpers && !self.is_using_a_tool() {
            self.chat();
        }
    }

    fn finish_tool(&self, tool: &Tool, error: Option<&str>) {
        let (span, took) = (&tool.span, tool.began.elapsed());
        if let Some(error) = error {
            meh_telemetry::failed(span, error);
        }
        let about = [
            ("gen_ai.operation.name", "execute_tool"),
            ("gen_ai.tool.name", tool.name.as_str()),
            ("gen_ai.agent.name", self.agent),
            ("error.type", error.unwrap_or_default()),
        ];
        span.in_scope(|| meh_telemetry::timed("gen_ai.execute_tool.duration", took, &about));
    }

    fn cut_off(self, by: CutOff) {
        self.end(Some(match by {
            CutOff::Agent => "agent_stopped",
            CutOff::Meh | CutOff::Unknown => "restarted",
        }));
    }

    fn finish(mut self, end: &TurnEnd, usage: &Usage) {
        let last = self.chat().span.clone();
        let span = &self.span;
        let input = usage.input + usage.cache_read + usage.cache_write;
        for (field, tokens) in [
            ("gen_ai.usage.input_tokens", input),
            ("gen_ai.usage.output_tokens", usage.output),
            ("gen_ai.usage.cache_read.input_tokens", usage.cache_read),
            (
                "gen_ai.usage.cache_creation.input_tokens",
                usage.cache_write,
            ),
        ] {
            if tokens > 0 {
                span.record(field, tokens);
                last.record(field, tokens);
            }
        }
        if let TurnEnd::Failed { error } = end {
            let error = meh_telemetry::content().then_some(error.as_str());
            span.in_scope(|| {
                tracing::warn!(
                    "exception.message" = error,
                    "gen_ai.conversation.id" = self.thread,
                    "a turn failed"
                );
            });
        }
        drop(last);
        self.end(match end {
            TurnEnd::Finished => None,
            TurnEnd::Interrupted => Some("cancelled"),
            TurnEnd::Failed { .. } => Some("agent_failed"),
        });
    }

    fn end(mut self, error: Option<&str>) {
        for tool in std::mem::take(&mut self.tools).values() {
            self.finish_tool(tool, error.or(Some("cancelled")));
        }
        if let (Some(chat), Some(error)) = (self.chat.take(), error) {
            meh_telemetry::failed(&chat.span, error);
        }
        let span = &self.span;
        if let Some(said) = &self.said {
            span.record("gen_ai.output.messages", message("assistant", said));
        }
        if let Some(error) = error {
            meh_telemetry::failed(span, error);
        }
        span.in_scope(|| {
            let about = [
                ("gen_ai.operation.name", "invoke_agent"),
                ("gen_ai.provider.name", self.provider),
                ("gen_ai.agent.name", self.agent),
                ("error.type", error.unwrap_or_default()),
            ];
            let took = self.began.elapsed();
            meh_telemetry::timed("gen_ai.client.invoke_agent.duration", took, &about);
        });
    }
}

fn text(content: &[Block]) -> String {
    let text = content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        _ => None,
    });
    let mut text = text.collect::<Vec<_>>().join("\n");
    text.truncate(text.floor_char_boundary(LONGEST));
    text
}

fn message(role: &str, text: &str) -> String {
    let parts = json!([{"type": "text", "content": text}]);
    json!([{"role": role, "parts": parts}]).to_string()
}

pub fn mcp(kind: &'static str, method: &str, tool: Option<&str>, from: Option<&str>) -> Span {
    let name = format!("{method} {}", tool.unwrap_or_default());
    info_span!(
        "mcp",
        sentry.op = if kind == "server" {
            "mcp.server"
        } else {
            "mcp.client"
        },
        sentry.name = name.trim_end(),
        sentry.trace = meh_telemetry::resume(from),
        otel.kind = kind,
        otel.status_code = Empty,
        "error.type" = Empty,
        mcp.method.name = method,
        gen_ai.operation.name = tool.map(|_| "execute_tool"),
        gen_ai.tool.name = tool,
    )
}

pub fn tool_in<'a>(method: &str, params: &'a Value) -> Option<&'a str> {
    (method == "tools/call")
        .then(|| params["name"].as_str())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::MessageId;
    use meh_telemetry::testing::{Recorded, spans};

    fn step(status: StepStatus) -> EventKind {
        EventKind::Step(Step {
            id: "call-1".into(),
            kind: StepKind::Run,
            tool: Some("commandExecution".into()),
            brief: None,
            subject: "cat secret-plan.md".into(),
            status,
            files: vec![],
            result: vec![],
            helper: None,
        })
    }

    fn a_turn(content: bool) -> Vec<Recorded> {
        let from = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
        spans(content, || {
            let mut traced = Traced::default();
            let choice = ModelChoice {
                model: "gpt-6-luna".into(),
                effort: Some("low".into()),
            };
            let asked = [Block::Text {
                text: "Read the secret plan".into(),
            }];
            traced.asked_by(Some(from.into()));
            traced.begin(ThreadId::made_at(1), Some(Harness::Codex), &choice, &asked);
            traced.saw(&step(StepStatus::Running));
            let here = traced.here();
            drop(mcp(
                "server",
                "tools/call",
                Some("ask_user"),
                here.as_deref(),
            ));
            traced.saw(&step(StepStatus::Done));
            traced.saw(&EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: Usage {
                    input: 100,
                    cache_read: 900,
                    output: 20,
                    ..Usage::default()
                }
                .into(),
            });
        })
    }

    #[test]
    fn a_turn_is_one_trace_with_its_tools_inside() {
        let spans = a_turn(true);
        let named = |name: &str| {
            let mut found = spans.iter().filter(|span| span.name == name);
            found
                .next()
                .unwrap_or_else(|| panic!("no {name} in {spans:#?}"))
        };
        let names: Vec<_> = spans.iter().map(|span| span.name.as_str()).collect();
        let expected = [
            "chat gpt-6-luna",
            "tools/call ask_user",
            "execute_tool commandExecution",
            "chat gpt-6-luna",
            "invoke_agent Codex",
        ];
        assert_eq!(names, expected, "each is sent once it's done");
        let turn = named("invoke_agent Codex");
        assert_ne!(turn.trace.to_string(), "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(turn.parent, None);
        assert_eq!(
            turn.data["sentry.previous_trace"],
            "0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-1"
        );
        for span in &spans[..4] {
            assert_eq!((span.trace, span.parent), (turn.trace, Some(turn.id)));
        }
        for data in [&turn.data, &spans[3].data] {
            assert_eq!(data["gen_ai.provider.name"], "openai");
            assert_eq!(data["gen_ai.request.model"], "gpt-6-luna");
            assert_eq!(data["gen_ai.usage.input_tokens"], 1000);
            assert_eq!(data["gen_ai.usage.cache_read.input_tokens"], 900);
        }
        let counted = spans[0].data.contains_key("gen_ai.usage.input_tokens");
        assert!(!counted, "only the last one has the turn's tokens");
    }

    #[test]
    fn a_transcript_has_every_message_in_order() {
        let block = |text: &str| [Block::text(text)];
        let says = |text: &str| EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: block(text).into(),
        };
        let spans = spans(true, || {
            let mut traced = Traced::default();
            let choice = ModelChoice {
                model: "gpt-6-luna".into(),
                effort: None,
            };
            let asked = block("Fix it");
            traced.begin(ThreadId::made_at(1), Some(Harness::Codex), &choice, &asked);
            traced.saw(&says("Looking"));
            traced.saw(&says("Found it"));
            traced.saw(&step(StepStatus::Running));
            traced.told(&block("Hurry"));
            traced.saw(&step(StepStatus::Done));
            traced.saw(&says("Done"));
            traced.saw(&EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: Usage::default().into(),
            });
        });
        let said = |span: &Recorded, key: &str| {
            let messages = span.data.get(key)?.as_str()?;
            let messages: Value = serde_json::from_str(messages).ok()?;
            Some(messages[0]["parts"][0]["content"].as_str()?.to_owned())
        };
        let chats = spans.iter().filter(|span| span.op == "gen_ai.chat");
        let both =
            |span| ["gen_ai.input.messages", "gen_ai.output.messages"].map(|key| said(span, key));
        let told: Vec<_> = chats.map(both).collect();
        let is = |text: &str| Some(text.to_owned());
        let expected = [
            [is("Fix it"), is("Looking")],
            [None, is("Found it")],
            [is("Hurry"), is("Done")],
        ];
        assert_eq!(told, expected);
    }

    #[test]
    fn a_helpers_tools_dont_interrupt_what_the_agent_is_saying() {
        let spans = spans(false, || {
            let mut traced = Traced::default();
            begin(&mut traced);
            for status in [StepStatus::Running, StepStatus::Done] {
                let EventKind::Step(mut step) = step(status) else {
                    continue;
                };
                step.helper = Some("call-0".into());
                traced.saw(&EventKind::Step(step));
            }
            traced.saw(&EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: Usage::default().into(),
            });
        });
        let chats = spans.iter().filter(|span| span.op == "gen_ai.chat");
        assert_eq!(chats.count(), 1);
    }

    fn begin(traced: &mut Traced) {
        let choice = ModelChoice {
            model: "gpt-6-luna".into(),
            effort: None,
        };
        traced.begin(ThreadId::made_at(1), Some(Harness::Codex), &choice, &[]);
    }

    fn ended_by(kind: &EventKind) -> Vec<Recorded> {
        spans(false, || {
            let mut traced = Traced::default();
            begin(&mut traced);
            traced.saw(&step(StepStatus::Running));
            traced.saw(kind);
        })
    }

    #[test]
    fn a_restart_is_told_apart_from_somebody_stopping_it() {
        let cut_off = |by| EventKind::Paused {
            window: String::new(),
            until_ms: 0,
            auto_resume: true,
            tries_again: false,
            cut_off: Some(by),
        };
        let stopped = EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            usage: Usage::default().into(),
        };
        for (kind, outcome) in [
            (cut_off(CutOff::Meh), "restarted"),
            (cut_off(CutOff::Agent), "agent_stopped"),
            (stopped, "cancelled"),
        ] {
            let spans = ended_by(&kind);
            let outcomes = spans.iter().map(|it| it.data.get("error.type"));
            let outcome = Value::from(outcome);
            let mut told: Vec<_> = outcomes.flatten().collect();
            told.dedup();
            assert_eq!(told, [&outcome], "{spans:#?}");
        }
    }

    #[test]
    fn every_turn_of_a_thread_is_in_one_trace_and_each_begins_its_own_branch() {
        let thread = ThreadId::made_at(1);
        let trace = format!("{:032x}", thread.as_u128());
        let from = |trace: &str| Some(format!("00-{trace}-b7ad6b7169203331-01"));
        let elsewhere = "0af7651916cd43dd8448eb211c80319c";
        let spans = spans(false, || {
            for asked_by in [None, from(elsewhere), from(&trace)] {
                let mut traced = Traced::default();
                traced.asked_by(asked_by);
                let choice = ModelChoice {
                    model: "gpt-6-luna".into(),
                    effort: None,
                };
                traced.begin(thread, Some(Harness::Codex), &choice, &[]);
            }
        });
        assert!(spans.iter().all(|span| span.trace.to_string() == trace));
        let turns = spans.iter().filter(|span| span.op == "gen_ai.invoke_agent");
        let turns: Vec<_> = turns.collect();
        assert!(turns.iter().all(|turn| turn.parent.is_none()));
        let previous = turns
            .iter()
            .map(|turn| turn.data.get("sentry.previous_trace"));
        let asked = Value::from(format!("{elsewhere}-b7ad6b7169203331-1"));
        assert_eq!(previous.collect::<Vec<_>>(), [None, Some(&asked), None]);
    }

    #[test]
    fn what_was_written_stays_out_unless_asked_for() {
        let has = |content| format!("{:?}", a_turn(content)).contains("secret");
        assert!(has(true));
        assert!(!has(false));
    }
}
