use crate::shape::{LEFT, UNSEEN};
use sentry::{Hub, metrics, protocol::SpanStatus};
use std::{
    sync::Arc,
    thread::{Scope, ScopedJoinHandle},
    time::Duration,
};
use tokio::task::{JoinHandle, spawn_blocking};
use tracing::{Span, dispatcher, field::Empty};

pub fn here() -> Option<String> {
    let span = sentry::configure_scope(|scope| scope.get_span())?;
    let mut headers = span.iter_headers();
    let (_, value) = headers.find(|(name, _)| *name == "sentry-trace")?;
    let mut parts = value.split('-');
    let (trace, span) = (parts.next()?, parts.next()?);
    let sampled = parts.next() != Some("0");
    Some(format!("00-{trace}-{span}-0{}", u8::from(sampled)))
}

pub fn resume(traceparent: Option<&str>) -> String {
    let Some([_, trace, span, flags]) = traceparent.and_then(|text| {
        let parts: Vec<_> = text.split('-').take(4).collect();
        <[&str; 4]>::try_from(parts).ok()
    }) else {
        return String::new();
    };
    let sampled = u8::from_str_radix(flags, 16).is_ok_and(|flags| flags & 1 == 1);
    format!("{trace}-{span}-{}", u8::from(sampled))
}

pub fn conversation(id: u128) -> String {
    let trace = format!("{id:032x}");
    format!("{trace}-{}-1", nobody_in(&trace))
}

pub(crate) fn nobody_in(trace: &str) -> &str {
    trace.get(16..).unwrap_or_default()
}

pub fn apart<T>(make: impl FnOnce() -> T) -> T {
    let hub = Arc::new(Hub::new_from_top(Hub::current()));
    hub.configure_scope(|scope| scope.set_span(None));
    Hub::run(hub, make)
}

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

#[expect(
    clippy::disallowed_methods,
    reason = "the one place that keeps the trace"
)]
pub fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    let span = Span::current();
    spawn_blocking(move || span.in_scope(work))
}

pub fn beside<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> ScopedJoinHandle<'scope, T> {
    let (span, listens) = (Span::current(), dispatcher::get_default(Clone::clone));
    scope.spawn(move || dispatcher::with_default(&listens, || span.in_scope(work)))
}

pub fn answered(span: &Span, code: Option<i32>) {
    if let Some(code) = code {
        span.record("process.exit.code", code);
    }
}

pub fn exited(span: &Span, code: Option<i32>) {
    answered(span, code);
    if code != Some(0) {
        failed(
            span,
            &code.map_or_else(|| "_OTHER".to_owned(), |code| code.to_string()),
        );
    }
}

pub fn failed(span: &Span, kind: &str) {
    if span.is_disabled() {
        return;
    }
    span.record("error.type", kind);
    span.record("otel.status_code", "ERROR");
    let status = match kind {
        "cancelled" | LEFT | UNSEEN => SpanStatus::Cancelled,
        "timeout" => SpanStatus::DeadlineExceeded,
        "restarted" => SpanStatus::Aborted,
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
    fn work_on_another_thread_stays_in_the_trace() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        crate::testing::spans(false, || {
            let _asked = tracing::info_span!("asked").entered();
            let work = || (std::thread::current().id(), here());
            let (thread, trace) = runtime.block_on(async { blocking(work).await.unwrap() });
            assert_ne!(thread, std::thread::current().id());
            assert!(trace.is_some());
            assert_eq!(trace, here());
        });
    }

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
