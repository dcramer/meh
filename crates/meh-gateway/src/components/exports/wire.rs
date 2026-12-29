#[cfg(test)]
mod tests;

use super::span::{CACHE_WRITTEN, COST, Kind, Said, Span};
use meh_link::release::VERSION;
use meh_telemetry::{environment, release};
use prost::{Message, Oneof};
use serde_json::Value;

const MOST_AT_ONCE: usize = 4 * 1024 * 1024;
const SENTRY_CACHE_WRITTEN: &str = "gen_ai.usage.cache_creation.input_tokens";
const SENTRY_COST: &str = "gen_ai.cost.total_tokens";
const SENTRY_RELEASE: &str = "sentry.release";
const FAILED: i32 = 2;
const SAMPLED: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dialect {
    Standard,
    Sentry,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Request {
    #[prost(message, repeated, tag = "1")]
    pub(super) resources: Vec<ResourceSpans>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct ResourceSpans {
    #[prost(message, optional, tag = "1")]
    pub(super) resource: Option<Resource>,
    #[prost(message, repeated, tag = "2")]
    pub(super) scopes: Vec<ScopeSpans>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Resource {
    #[prost(message, repeated, tag = "1")]
    pub(super) attributes: Vec<KeyValue>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct ScopeSpans {
    #[prost(message, optional, tag = "1")]
    scope: Option<Scope>,
    #[prost(message, repeated, tag = "2")]
    pub(super) spans: Vec<WireSpan>,
}

#[derive(Clone, PartialEq, Message)]
struct Scope {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(string, tag = "2")]
    version: String,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct WireSpan {
    #[prost(bytes = "vec", tag = "1")]
    pub(super) trace: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub(super) id: Vec<u8>,
    #[prost(bytes = "vec", tag = "4")]
    pub(super) parent: Vec<u8>,
    #[prost(string, tag = "5")]
    pub(super) name: String,
    #[prost(int32, tag = "6")]
    kind: i32,
    #[prost(fixed64, tag = "7")]
    start: u64,
    #[prost(fixed64, tag = "8")]
    end: u64,
    #[prost(message, repeated, tag = "9")]
    pub(super) attributes: Vec<KeyValue>,
    #[prost(message, repeated, tag = "13")]
    links: Vec<WireLink>,
    #[prost(message, optional, tag = "15")]
    status: Option<Status>,
    #[prost(fixed32, tag = "16")]
    flags: u32,
}

#[derive(Clone, PartialEq, Message)]
struct WireLink {
    #[prost(bytes = "vec", tag = "1")]
    trace: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    span: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
struct Status {
    #[prost(string, tag = "2")]
    message: String,
    #[prost(int32, tag = "3")]
    code: i32,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct KeyValue {
    #[prost(string, tag = "1")]
    pub(super) key: String,
    #[prost(message, optional, tag = "2")]
    pub(super) value: Option<AnyValue>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct AnyValue {
    #[prost(oneof = "Any", tags = "1, 2, 3, 4, 5, 6")]
    pub(super) is: Option<Any>,
}

#[derive(Clone, PartialEq, Oneof)]
pub(super) enum Any {
    #[prost(string, tag = "1")]
    Text(String),
    #[prost(bool, tag = "2")]
    Is(bool),
    #[prost(int64, tag = "3")]
    Count(i64),
    #[prost(double, tag = "4")]
    Amount(f64),
    #[prost(message, tag = "5")]
    List(List),
    #[prost(message, tag = "6")]
    Map(Map),
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct List {
    #[prost(message, repeated, tag = "1")]
    values: Vec<AnyValue>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Map {
    #[prost(message, repeated, tag = "1")]
    values: Vec<KeyValue>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Response {
    #[prost(message, optional, tag = "1")]
    pub(super) partly: Option<Partly>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Partly {
    #[prost(int64, tag = "1")]
    pub(super) rejected: i64,
    #[prost(string, tag = "2")]
    pub(super) why: String,
}

fn any(is: Any) -> AnyValue {
    AnyValue { is: Some(is) }
}

fn key_value(key: &str, value: AnyValue) -> KeyValue {
    KeyValue {
        key: key.to_owned(),
        value: Some(value),
    }
}

fn says(key: &str, text: &str) -> KeyValue {
    key_value(key, any(Any::Text(text.to_owned())))
}

fn whole(value: &Value) -> AnyValue {
    AnyValue {
        is: match value {
            Value::Null => None,
            Value::Bool(is) => Some(Any::Is(*is)),
            Value::Number(number) => Some(match number.as_i64() {
                Some(count) => Any::Count(count),
                None => Any::Amount(number.as_f64().unwrap_or_default()),
            }),
            Value::String(text) => Some(Any::Text(text.clone())),
            Value::Array(all) => Some(Any::List(List {
                values: all.iter().map(whole).collect(),
            })),
            Value::Object(all) => Some(Any::Map(Map {
                values: all
                    .iter()
                    .map(|(key, it)| key_value(key, whole(it)))
                    .collect(),
            })),
        },
    }
}

impl Dialect {
    fn value(self, said: Said) -> AnyValue {
        any(match said {
            Said::Text(text) => Any::Text(text),
            Said::Count(count) => Any::Count(count.try_into().unwrap_or(i64::MAX)),
            Said::Amount(amount) => Any::Amount(amount),
            Said::Is(is) => Any::Is(is),
            Said::Whole(value) if self == Self::Sentry => Any::Text(as_text(&value)),
            Said::Whole(value) => return whole(&value),
        })
    }

    fn name(self, name: &'static str) -> &'static str {
        match name {
            CACHE_WRITTEN if self == Self::Sentry => SENTRY_CACHE_WRITTEN,
            COST if self == Self::Sentry => SENTRY_COST,
            name => name,
        }
    }

    fn span(self, span: Span) -> WireSpan {
        let about = span.about.into_iter();
        let release = (self == Self::Sentry).then(|| says(SENTRY_RELEASE, &release()));
        WireSpan {
            trace: span.trace.to_vec(),
            id: span.id.to_vec(),
            parent: span.parent.map(Vec::from).unwrap_or_default(),
            name: span.name,
            kind: match span.kind {
                Kind::Internal => 1,
                Kind::Client => 3,
            },
            start: nanos(span.start_ms),
            end: nanos(span.end_ms.max(span.start_ms)),
            attributes: about
                .map(|(name, said)| key_value(self.name(name), self.value(said)))
                .chain(release)
                .collect(),
            links: span
                .links
                .iter()
                .map(|link| WireLink {
                    trace: link.trace.to_vec(),
                    span: link.span.to_vec(),
                })
                .collect(),
            status: span.failed.map(|failed| Status {
                message: failed.why.unwrap_or_else(|| failed.is.to_owned()),
                code: FAILED,
            }),
            flags: SAMPLED,
        }
    }
}

fn as_text(value: &Value) -> String {
    match value {
        Value::Object(all) if all.len() == 1 => match all.get("value") {
            Some(Value::String(text)) => text.clone(),
            _ => value.to_string(),
        },
        _ => value.to_string(),
    }
}

fn nanos(ms: u64) -> u64 {
    ms.saturating_mul(1_000_000)
}

pub(super) struct Packer {
    dialect: Dialect,
    resource: Resource,
    scope: Scope,
    spans: Vec<WireSpan>,
    bytes: usize,
}

impl Packer {
    pub(super) fn new(dialect: Dialect, device: &str) -> Self {
        let about = [
            ("service.name", "meh"),
            ("service.version", VERSION),
            ("deployment.environment.name", environment()),
            ("host.name", device),
        ];
        Self {
            dialect,
            resource: Resource {
                attributes: about.map(|(key, text)| says(key, text)).to_vec(),
            },
            scope: Scope {
                name: "meh".to_owned(),
                version: VERSION.to_owned(),
            },
            spans: vec![],
            bytes: 0,
        }
    }

    pub(super) fn takes(&mut self, spans: Vec<Span>) -> Vec<Vec<u8>> {
        let mut full = vec![];
        for span in spans {
            let span = self.dialect.span(span);
            let bytes = span.encoded_len();
            if self.bytes + bytes > MOST_AT_ONCE {
                full.extend(self.packs());
            }
            self.bytes += bytes;
            self.spans.push(span);
        }
        full
    }

    pub(super) fn packs(&mut self) -> Option<Vec<u8>> {
        if self.spans.is_empty() {
            return None;
        }
        self.bytes = 0;
        let request = Request {
            resources: vec![ResourceSpans {
                resource: Some(self.resource.clone()),
                scopes: vec![ScopeSpans {
                    scope: Some(self.scope.clone()),
                    spans: std::mem::take(&mut self.spans),
                }],
            }],
        };
        Some(request.encode_to_vec())
    }
}
