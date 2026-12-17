use crate::{
    Setting, exception,
    outbox::{Reader, repacked},
};
use sentry::{
    ClientOptions,
    integrations::tracing::{ErrorLayer, SpanLayer},
    protocol::{EnvelopeItem, SpanId, TraceId},
};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap};
use tracing_subscriber::prelude::*;

thread_local! {
    static CONTENT: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) fn content() -> Option<bool> {
    CONTENT.get()
}

#[derive(Clone, Debug)]
pub struct Recorded {
    pub name: String,
    pub op: String,
    pub trace: TraceId,
    pub id: SpanId,
    pub parent: Option<SpanId>,
    pub data: BTreeMap<String, Value>,
}

pub fn spans(content: bool, run: impl FnOnce()) -> Vec<Recorded> {
    CONTENT.set(Some(content));
    let options = ClientOptions::new().traces_sample_rate(1.0);
    let envelopes = sentry::test::with_captured_envelopes_options(
        || {
            let layers = tracing_subscriber::registry().with(SpanLayer::new());
            tracing::subscriber::with_default(layers, run);
        },
        options,
    );
    let items = envelopes.iter().flat_map(|envelope| envelope.items());
    let mut all = vec![];
    for item in items {
        let EnvelopeItem::Transaction(sent) = item else {
            continue;
        };
        let Some(sentry::protocol::Context::Trace(own)) = sent.contexts.get("trace") else {
            continue;
        };
        all.push(Recorded {
            name: sent.name.clone().unwrap_or_default(),
            op: own.op.clone().unwrap_or_default(),
            trace: own.trace_id,
            id: own.span_id,
            parent: own.parent_span_id,
            data: own.data.clone().into_iter().collect(),
        });
        all.extend(sent.spans.iter().map(|span| Recorded {
            name: span.description.clone().unwrap_or_default(),
            op: span.op.clone().unwrap_or_default(),
            trace: span.trace_id,
            id: span.span_id,
            parent: span.parent_span_id,
            data: span.data.clone().into_iter().collect(),
        }));
    }
    all
}

pub fn reports(full: bool, run: impl FnOnce()) -> Vec<Value> {
    let options = ClientOptions::new()
        .attach_stacktrace(true)
        .before_send(|event| Some(exception::found(event)));
    let envelopes = sentry::test::with_captured_envelopes_options(
        || {
            let layers = tracing_subscriber::registry().with(ErrorLayer::new());
            tracing::subscriber::with_default(layers, run);
        },
        sentry::apply_defaults(options),
    );
    let setting = Setting {
        share: true,
        dsn: Some("https://key@example.com/7".to_owned()),
        full,
        install: None,
    };
    let receiver = setting.receiver().unwrap();
    let sent = envelopes.iter().map(|envelope| {
        let bytes = repacked(envelope, &receiver, Reader::Anybody).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        serde_json::from_str(text.lines().nth(2).unwrap()).unwrap()
    });
    sent.collect()
}
