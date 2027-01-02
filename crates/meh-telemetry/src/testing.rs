use crate::{
    Receiver, Uuid, exception,
    outbox::{Reader, repacked},
};
use sentry::{
    ClientOptions,
    integrations::tracing::{ErrorLayer, SpanLayer},
    protocol::{EnvelopeItem, SpanId, TraceId},
};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap, sync::RwLock, time::SystemTime};
use tracing_subscriber::prelude::*;

thread_local! {
    static CONTENT: Cell<Option<bool>> = const { Cell::new(None) };
}

static BUILT_IN: RwLock<Option<String>> = RwLock::new(None);

pub fn build_in(address: &str) {
    *BUILT_IN.write().unwrap() = Some(address.to_owned());
}

pub fn has_receiver() -> bool {
    crate::outbox::has_receiver()
}

pub(crate) fn built_in() -> Option<String> {
    BUILT_IN.read().unwrap().clone()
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
    pub began: SystemTime,
    pub ended: Option<SystemTime>,
    pub data: BTreeMap<String, Value>,
}

pub fn spans(content: bool, run: impl FnOnce()) -> Vec<Recorded> {
    CONTENT.set(Some(content));
    let options = ClientOptions::new().traces_sampler(|context| {
        f32::from(u8::from(crate::envelope_enrich::should_sample(context)))
    });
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
            parent: own.parent_span_id.filter(|parent| {
                parent.to_string() != crate::trace::nobody_in(&own.trace_id.to_string())
            }),
            began: sent.start_timestamp,
            ended: sent.timestamp,
            data: own.data.clone().into_iter().collect(),
        });
        all.extend(sent.spans.iter().map(|span| Recorded {
            name: span.description.clone().unwrap_or_default(),
            op: span.op.clone().unwrap_or_default(),
            trace: span.trace_id,
            id: span.span_id,
            parent: span.parent_span_id,
            began: span.start_timestamp,
            ended: span.timestamp,
            data: span.data.clone().into_iter().collect(),
        }));
    }
    all
}

pub fn happenings(run: impl FnOnce()) -> Vec<Value> {
    let envelopes = sentry::test::with_captured_envelopes(run);
    let mut receiver = Receiver::at("https://key@example.com/7").unwrap();
    receiver.is_for(Uuid::from_u128(7));
    let mut all = vec![];
    for envelope in &envelopes {
        let Some(bytes) = repacked(envelope, &receiver, Reader::Us) else {
            continue;
        };
        let text = String::from_utf8(bytes).unwrap();
        let mut lines = text.lines().skip(1);
        if !lines.next().unwrap().contains(r#""type":"log""#) {
            continue;
        }
        let sent: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        for item in sent["items"].as_array().unwrap() {
            let attributes = item["attributes"].as_object().unwrap().iter();
            let mut about: Value = attributes
                .map(|(name, it)| (name.clone(), it["value"].clone()))
                .collect();
            assert_eq!(item["body"], about["event.name"]);
            about["level"] = item["level"].clone();
            all.push(about);
        }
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
    let receiver = Receiver::at("https://key@example.com/7").unwrap();
    let reader = if full { Reader::Developer } else { Reader::Us };
    let sent = envelopes.iter().map(|envelope| {
        let bytes = repacked(envelope, &receiver, reader).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        serde_json::from_str(text.lines().nth(2).unwrap()).unwrap()
    });
    sent.collect()
}
