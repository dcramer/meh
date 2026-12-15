//! Carrying one trace across computers, and saying how spans ended.
//!
//! Between computers it travels as W3C's `traceparent`, which every OpenTelemetry
//! tool reads. Sentry's own header says the same things in another order.

use sentry::{metrics, protocol::SpanStatus};
use std::time::Duration;
use tracing::{Span, field::Empty};

/// Where in which trace this is, for whoever carries on with the work.
pub fn here() -> Option<String> {
    let span = sentry::configure_scope(|scope| scope.get_span())?;
    let mut headers = span.iter_headers();
    let (_, value) = headers.find(|(name, _)| *name == "sentry-trace")?;
    let mut parts = value.split('-');
    let (trace, span) = (parts.next()?, parts.next()?);
    let sampled = parts.next() != Some("0");
    Some(format!("00-{trace}-{span}-0{}", u8::from(sampled)))
}

/// A `traceparent` as the `sentry.trace` field of a span that carries it on. Without
/// one, or with nonsense, the span starts a trace of its own.
pub fn resume(traceparent: Option<&str>) -> String {
    let Some([_, trace, span, flags]) = traceparent.and_then(|text| {
        let parts: Vec<_> = text.split('-').take(4).collect();
        <[&str; 4]>::try_from(parts).ok()
    }) else {
        return String::new();
    };
    // The lowest bit means it's being recorded.
    let sampled = u8::from_str_radix(flags, 16).is_ok_and(|flags| flags & 1 == 1);
    format!("{trace}-{span}-{}", u8::from(sampled))
}

/// Running another program, if that's part of something being traced. `verb` is its
/// first argument, such as `worktree`. The rest can hold anything, so it's left out.
pub fn process(program: &str, verb: &str) -> Span {
    if Span::current().is_none() {
        return Span::none();
    }
    tracing::info_span!(
        "process",
        sentry.op = "process",
        sentry.name = format!("{program} {verb}").trim_end(),
        otel.kind = "client",
        otel.status_code = Empty,
        "error.type" = Empty,
        process.executable.name = program,
        process.exit.code = Empty,
    )
}

/// The program finished. `None` means a signal ended it, or it never started.
pub fn exited(span: &Span, code: Option<i32>) {
    if let Some(code) = code {
        span.record("process.exit.code", code);
    }
    if code != Some(0) {
        failed(
            span,
            &code.map_or_else(|| "_OTHER".to_owned(), |code| code.to_string()),
        );
    }
}

/// Mark a span as failed. `kind` is `error.type`: one of a few, never a sentence.
pub fn failed(span: &Span, kind: &str) {
    if span.is_disabled() {
        return;
    }
    span.record("error.type", kind);
    span.record("otel.status_code", "ERROR");
    let status = match kind {
        "cancelled" => SpanStatus::Cancelled,
        "timeout" => SpanStatus::DeadlineExceeded,
        _ => SpanStatus::InternalError,
    };
    span.in_scope(|| {
        sentry::configure_scope(|scope| {
            if let Some(span) = scope.get_span() {
                span.set_status(status);
            }
        });
    });
}

/// How long something took, as one of the conventions' duration metrics.
pub fn timed(name: &'static str, took: Duration, about: &[(&'static str, &str)]) {
    let metric = metrics::distribution(name, took.as_secs_f64()).unit("second");
    about
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .fold(metric, |metric, (name, value)| {
            metric.attribute(*name, (*value).to_owned())
        })
        .capture();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trace_keeps_its_ids_on_the_way() {
        let (trace, span) = ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331");
        let parent = |flags| resume(Some(&format!("00-{trace}-{span}-{flags}")));
        assert_eq!(parent("01"), format!("{trace}-{span}-1"));
        assert_eq!(parent("00"), format!("{trace}-{span}-0"));
        assert_eq!(resume(Some("nonsense")), "");
        assert_eq!(resume(None), "");
    }
}
