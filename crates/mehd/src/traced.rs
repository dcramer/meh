//! Turns and the tools used in them, as OpenTelemetry's conventions for generative AI
//! describe them. Everything here comes out of a thread's own events, so it's the same
//! for every agent.

use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, Step, StepKind, StepStatus, TurnEnd, Usage},
    id::ThreadId,
    profile::Harness,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tracing::{Span, field::Empty, info_span};

/// Enough to see what went on. A whole build log would be more than Sentry takes.
const LONGEST: usize = 16 * 1024;

/// Follows one thread.
#[derive(Default)]
pub struct Traced {
    turn: Option<Turn>,
    /// Whoever sent the message that the next turn is about.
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
    /// A message came, as part of this trace.
    pub fn asked_by(&mut self, traceparent: Option<String>) {
        self.asked_by = traceparent.or(self.asked_by.take());
    }

    /// The span of the turn that's running, or of none.
    pub fn span(&self) -> Span {
        self.turn
            .as_ref()
            .map_or_else(Span::none, |turn| turn.span.clone())
    }

    /// Where the turn is in its trace, for what the agent asks of meh meanwhile.
    pub fn here(&self) -> Option<String> {
        let turn = self.turn.as_ref()?;
        turn.span.in_scope(meh_telemetry::here)
    }

    /// A turn is about to start. Starting its agent is part of it.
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
        let span = info_span!(
            "invoke_agent",
            sentry.op = "gen_ai.invoke_agent",
            sentry.name = format!("invoke_agent {agent}").trim_end(),
            sentry.trace = meh_telemetry::resume(self.asked_by.take().as_deref()),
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

    /// Something happened in the thread.
    pub fn saw(&mut self, kind: &EventKind) {
        if let EventKind::TurnFinished { end, usage } = kind {
            if let Some(turn) = self.turn.take() {
                turn.finish(end, usage);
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
            // Inside it, because Sentry's layer goes by what's entered and not by `parent:`.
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

    fn finish(mut self, end: &TurnEnd, usage: &Usage) {
        // What was still running was cut off with the turn.
        for (_, (span, began, name)) in std::mem::take(&mut self.tools) {
            self.finish_tool(&span, began.elapsed(), &name, Some("cancelled"));
        }
        let span = &self.span;
        // The conventions count cached tokens as input too.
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
        if let Some(said) = &self.said {
            span.record("gen_ai.output.messages", message("assistant", said));
        }
        let error = match end {
            TurnEnd::Finished => None,
            TurnEnd::Interrupted => Some("cancelled"),
            TurnEnd::Failed { .. } => Some("agent_failed"),
        };
        if let Some(error) = error {
            meh_telemetry::failed(span, error);
        }
        span.in_scope(|| {
            if let TurnEnd::Failed { error } = end {
                // The agent's own words, which can be about anything.
                let error = meh_telemetry::content().then_some(error.as_str());
                tracing::warn!(
                    "exception.message" = error,
                    "gen_ai.conversation.id" = self.thread,
                    "a turn failed"
                );
            }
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

/// One message, in the shape the conventions give it.
fn message(role: &str, text: &str) -> String {
    let parts = json!([{"type": "text", "content": text}]);
    json!([{"role": role, "parts": parts}]).to_string()
}

/// A request in the Model Context Protocol. `kind` is OpenTelemetry's: `server` for
/// meh's own tools, `client` for a server meh passes it on to.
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

/// The tool a `tools/call` is about.
pub fn tool_in<'a>(method: &str, params: &'a Value) -> Option<&'a str> {
    (method == "tools/call")
        .then(|| params["name"].as_str())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Usage;
    use meh_telemetry::testing::{Recorded, spans};

    fn step(status: StepStatus) -> EventKind {
        EventKind::Step(Step {
            id: "call-1".into(),
            kind: StepKind::Run,
            tool: Some("commandExecution".into()),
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
            traced.begin(ThreadId::new(1), Some(Harness::Codex), &choice, &asked);
            traced.saw(&step(StepStatus::Running));
            // What the agent asks of meh meanwhile, which comes in from elsewhere.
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
        // Carries on where the app that sent the message started.
        assert_eq!(turn.trace.to_string(), "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(turn.parent.unwrap().to_string(), "b7ad6b7169203331");
        for inside in ["execute_tool commandExecution", "tools/call ask_user"] {
            let span = named(inside);
            assert_eq!((span.trace, span.parent), (turn.trace, Some(turn.id)));
        }
        let data = &turn.data;
        assert_eq!(data["gen_ai.provider.name"], "openai");
        assert_eq!(data["gen_ai.request.model"], "gpt-6-luna");
        // Input counts what came from the cache too, as the conventions have it.
        assert_eq!(data["gen_ai.usage.input_tokens"], 1000);
        assert_eq!(data["gen_ai.usage.cache_read.input_tokens"], 900);
    }

    #[test]
    fn what_was_written_stays_out_unless_asked_for() {
        let has = |content| format!("{:?}", a_turn(content)).contains("secret");
        assert!(has(true));
        assert!(!has(false));
    }
}
