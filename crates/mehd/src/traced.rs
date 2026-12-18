use meh_proto::{
    content::Block,
    event::{CutOff, EventKind, ModelChoice, Step, StepKind, StepStatus, TurnEnd, Usage},
    id::ThreadId,
    profile::Harness,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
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
    tools: HashMap<String, (Span, Instant, String)>,
    said: Option<String>,
}

impl Traced {
    pub fn asked_by(&mut self, traceparent: Option<String>) {
        self.asked_by = traceparent.or(self.asked_by.take());
    }

    pub fn goes_on_from(&mut self, cut_off: Option<String>) {
        self.asked_by = self.asked_by.take().or(cut_off);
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
        let thread = thread.to_string();
        let asked_by = meh_telemetry::resume(self.asked_by.take().as_deref());
        let span = info_span!(
            "invoke_agent",
            sentry.op = "gen_ai.invoke_agent",
            sentry.name = format!("invoke_agent {agent}").trim_end(),
            sentry.previous_trace = (!asked_by.is_empty()).then_some(asked_by),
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
            gen_ai.usage.cache_write.input_tokens = Empty,
            gen_ai.input.messages = Empty,
            gen_ai.output.messages = Empty,
        );
        if meh_telemetry::content() && !content.is_empty() {
            span.record("gen_ai.input.messages", message("user", &text(content)));
        }
        self.turn = Some(Turn {
            span,
            began: Instant::now(),
            agent,
            provider,
            thread,
            tools: HashMap::new(),
            said: None,
        });
    }

    pub fn saw(&mut self, kind: &EventKind) {
        if let EventKind::TurnFinished { end, usage } = kind {
            if let Some(turn) = self.turn.take() {
                turn.finish(end, usage);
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
            EventKind::AgentMessage { content, .. } if meh_telemetry::content() => {
                turn.said = Some(text(content));
            }
            _ => {}
        }
    }
}

impl Turn {
    fn step(&mut self, step: &Step) {
        let name = step.tool.as_deref().unwrap_or(match step.kind {
            StepKind::Read => "read",
            StepKind::Edit => "edit",
            StepKind::Run => "run",
            StepKind::Search => "search",
            StepKind::Other => "other",
        });
        let (span, began, name) = self.tools.remove(&step.id).unwrap_or_else(|| {
            let span = self.span.in_scope(|| {
                info_span!(
                    "execute_tool",
                    sentry.op = "gen_ai.execute_tool",
                    sentry.name = format!("execute_tool {name}"),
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
            (span, Instant::now(), name.to_owned())
        });
        if meh_telemetry::content() {
            span.record("gen_ai.tool.call.arguments", step.subject.as_str());
        }
        if step.status == StepStatus::Running {
            self.tools.insert(step.id.clone(), (span, began, name));
            return;
        }
        if meh_telemetry::content() && !step.result.is_empty() {
            span.record("gen_ai.tool.call.result", text(&step.result));
        }
        let error = (step.status == StepStatus::Failed).then_some("tool_failed");
        self.finish_tool(&span, began.elapsed(), &name, error);
    }

    fn finish_tool(&self, span: &Span, took: Duration, name: &str, error: Option<&str>) {
        if let Some(error) = error {
            meh_telemetry::failed(span, error);
        }
        let about = [
            ("gen_ai.operation.name", "execute_tool"),
            ("gen_ai.tool.name", name),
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

    fn finish(self, end: &TurnEnd, usage: &Usage) {
        let span = &self.span;
        let input = usage.input + usage.cache_read + usage.cache_write;
        for (field, tokens) in [
            ("gen_ai.usage.input_tokens", input),
            ("gen_ai.usage.output_tokens", usage.output),
            ("gen_ai.usage.cache_read.input_tokens", usage.cache_read),
            ("gen_ai.usage.cache_write.input_tokens", usage.cache_write),
        ] {
            if tokens > 0 {
                span.record(field, tokens);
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
        self.end(match end {
            TurnEnd::Finished => None,
            TurnEnd::Interrupted => Some("cancelled"),
            TurnEnd::Failed { .. } => Some("agent_failed"),
        });
    }

    fn end(mut self, error: Option<&str>) {
        for (_, (span, began, name)) in std::mem::take(&mut self.tools) {
            self.finish_tool(&span, began.elapsed(), &name, error.or(Some("cancelled")));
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
                },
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
        let turn = named("invoke_agent Codex");
        assert_ne!(turn.trace.to_string(), "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(turn.parent, None);
        assert_eq!(
            turn.data["sentry.previous_trace"],
            "0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-1"
        );
        for inside in ["execute_tool commandExecution", "tools/call ask_user"] {
            let span = named(inside);
            assert_eq!((span.trace, span.parent), (turn.trace, Some(turn.id)));
        }
        let data = &turn.data;
        assert_eq!(data["gen_ai.provider.name"], "openai");
        assert_eq!(data["gen_ai.request.model"], "gpt-6-luna");
        assert_eq!(data["gen_ai.usage.input_tokens"], 1000);
        assert_eq!(data["gen_ai.usage.cache_read.input_tokens"], 900);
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
            usage: Usage::default(),
        };
        for (kind, outcome) in [
            (cut_off(CutOff::Meh), "restarted"),
            (cut_off(CutOff::Agent), "agent_stopped"),
            (stopped, "cancelled"),
        ] {
            let spans = ended_by(&kind);
            assert_eq!(spans.len(), 2, "{spans:#?}");
            assert!(spans.iter().all(|it| it.data["error.type"] == outcome));
        }
    }

    #[test]
    fn a_turn_that_goes_on_follows_the_one_that_was_cut_off_unless_somebody_asked() {
        let before = |last: u8| Some(format!("00-{:032x}-{:016x}-01", 7, last));
        for (asked, span) in [(None, 1), (before(2), 2)] {
            let spans = spans(false, || {
                let mut traced = Traced::default();
                traced.asked_by(asked);
                traced.goes_on_from(before(1));
                begin(&mut traced);
            });
            let previous = &spans[0].data["sentry.previous_trace"];
            assert_eq!(previous, &format!("{:032x}-{span:016x}-1", 7));
        }
    }

    #[test]
    fn what_was_written_stays_out_unless_asked_for() {
        let has = |content| format!("{:?}", a_turn(content)).contains("secret");
        assert!(has(true));
        assert!(!has(false));
    }
}
