use crate::{Uuid, exception::FIELDS, trace::nobody_in};
use sentry::TransactionContext;
use serde_json::{Value, json};
use std::sync::{LazyLock, RwLock};

const UNTRACED: [&str; 11] = [
    "GET /v2/builds/{sum}",
    "GET /v2/threads/{thread}/screens",
    "POST /link/reports",
    "POST /link/tunnels/{to}",
    "POST /v2/builds/{sum}",
    "POST /v2/threads/{thread}/folder/watch",
    "POST /v2/threads/{thread}/ports/{port}/connect",
    "POST /v2/views/wait",
    "thread/see_screens",
    "thread/watch_folder",
    "worker/take_part",
];
pub const LEFT: &str = "left";
pub const UNSEEN: &str = "unseen";

pub fn is_untraced(name: &str) -> bool {
    UNTRACED.contains(&name)
}

pub(crate) fn should_sample(context: &TransactionContext) -> bool {
    context.sampled() != Some(false) && !is_untraced(context.name())
}

const PREVIOUS: &str = "sentry.previous_trace";
const THREAD: &str = "gen_ai.conversation.id";

static WAY: RwLock<Option<&'static str>> = RwLock::new(None);
static SESSION: LazyLock<String> = LazyLock::new(|| Uuid::new_v4().simple().to_string());

pub fn set_gateway_transport(way: &'static str) {
    if let Ok(mut held) = WAY.write() {
        *held = Some(way);
    }
}

fn system() -> &'static str {
    match std::env::consts::OS {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "ios" => "iOS",
        other => other,
    }
}

pub(crate) fn complete(kind: &str, body: &mut Value) {
    match kind {
        "transaction" => transaction(body),
        "event" => event(body),
        "log" | "trace_metric" => {
            for item in body["items"].as_array_mut().into_iter().flatten() {
                for (name, value) in place() {
                    item["attributes"][name] = json!({"value": value, "type": "string"});
                }
            }
        }
        _ => {}
    }
}

fn place() -> impl Iterator<Item = (&'static str, Value)> {
    let way = WAY.read().ok().and_then(|way| *way);
    let place = [
        ("session.id", Some(SESSION.as_str())),
        ("os.name", Some(system())),
        ("meh.way", way),
    ];
    let known = |(name, value): (_, Option<&str>)| Some((name, Value::from(value?)));
    place.into_iter().filter_map(known)
}

fn event(event: &mut Value) {
    let thread = event["contexts"][FIELDS][THREAD].clone();
    let Some(event) = event.as_object_mut() else {
        return;
    };
    let tags = event.entry("tags").or_insert_with(|| json!({}));
    tags["session.id"] = SESSION.as_str().into();
    if thread.is_string() {
        tags[THREAD] = thread;
    }
}

fn transaction(transaction: &mut Value) {
    let service = transaction["tags"]["service.name"].clone();
    let place: Vec<_> = [("service.name", service)]
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .chain(place())
        .collect();
    let trace = &mut transaction["contexts"]["trace"];
    describe(trace, &place);
    link(trace);
    begins_a_turn(trace);
    for span in transaction["spans"].as_array_mut().into_iter().flatten() {
        describe(span, &place);
    }
}

fn describe(span: &mut Value, place: &[(&str, Value)]) {
    let Some(span) = span.as_object_mut() else {
        return;
    };
    let data = span.entry("data").or_insert_with(|| json!({}));
    let Some(data) = data.as_object_mut() else {
        return;
    };
    for (name, value) in place {
        data.insert((*name).to_owned(), value.clone());
    }
}

fn begins_a_turn(trace: &mut Value) {
    let id = trace["trace_id"].as_str().unwrap_or_default();
    if trace["parent_span_id"] == nobody_in(id)
        && let Some(trace) = trace.as_object_mut()
    {
        trace.remove("parent_span_id");
    }
}

fn link(trace: &mut Value) {
    let Some(data) = trace["data"].as_object_mut() else {
        return;
    };
    let previous = data.get(PREVIOUS).and_then(Value::as_str);
    let Some(link) = previous.and_then(read_link) else {
        data.remove(PREVIOUS);
        return;
    };
    trace["links"] = json!([link]);
}

fn read_link(previous: &str) -> Option<Value> {
    let is_id = |id: &str, length| id.len() == length && id.bytes().all(|b| b.is_ascii_hexdigit());
    let parts: Vec<_> = previous.split('-').collect();
    let [trace, span, sampled @ ("0" | "1")] = parts[..] else {
        return None;
    };
    (is_id(trace, 32) && is_id(span, 16)).then(|| {
        json!({
            "trace_id": trace,
            "span_id": span,
            "sampled": sampled == "1",
            "attributes": {"sentry.link.type": "previous_trace"},
        })
    })
}

pub(crate) fn is_retry_while_offline(transaction: &Value) -> bool {
    let trace = &transaction["contexts"]["trace"];
    trace["op"] == "http.client" && trace["data"]["error.type"] == "connection_error"
}

pub(crate) fn remove_untraced_spans(transaction: &mut Value) {
    if let Some(spans) = transaction["spans"].as_array_mut() {
        spans.retain(|span| {
            let name = span["description"].as_str().unwrap_or_default();
            !is_untraced(name) || !span["data"]["error.type"].is_null()
        });
    }
}

pub(crate) fn only_what_happened(log: &mut Value) -> bool {
    let Some(items) = log["items"].as_array_mut() else {
        return false;
    };
    items.retain(crate::events::is_one);
    !items.is_empty()
}

pub(crate) fn whose(items: &mut Value, install: Uuid) {
    let user = json!({"value": install, "type": "string"});
    for item in items["items"].as_array_mut().into_iter().flatten() {
        item["attributes"]["user.id"] = user.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn did(name: &str, data: &Value, inside: &[(&str, Option<&str>)]) -> Value {
        let spans = inside.iter().map(|(name, error)| {
            json!({
                "description": name, "start_timestamp": 0.0, "timestamp": 0.1,
                "data": {"error.type": error},
            })
        });
        json!({
            "transaction": name,
            "start_timestamp": 0.0, "timestamp": 0.1,
            "tags": {"service.name": "mehd"},
            "contexts": {"trace": {"op": "http.server", "data": data}},
            "spans": spans.collect::<Vec<_>>(),
        })
    }

    #[test]
    fn whoever_starts_a_trace_decides_for_everyone_in_it() {
        let (trace, span) = ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331");
        let should_sample = |name: &str, flags: &str| {
            let from = crate::resume(Some(&format!("00-{trace}-{span}-{flags}")));
            let from = [("sentry-trace", from.as_str())];
            should_sample(&TransactionContext::continue_from_headers(name, "op", from))
        };
        assert!(should_sample("thread/panels", "01"));
        assert!(!should_sample("thread/panels", "00"));
        assert!(super::should_sample(&TransactionContext::new(
            "GET /", "op"
        )));
        for name in UNTRACED {
            assert!(!should_sample(name, "01"), "{name}");
            assert!(!super::should_sample(&TransactionContext::new(name, "op")));
        }
    }

    #[test]
    fn trying_again_while_the_gateway_is_away_isnt_told_unless_somebody_waited() {
        let error = Some("connection_error");
        let mut alone = did("POST", &json!({"error.type": error}), &[]);
        alone["contexts"]["trace"]["op"] = "http.client".into();
        assert!(is_retry_while_offline(&alone));
        let asked = did("send message", &Value::Null, &[("POST", error)]);
        assert!(!is_retry_while_offline(&asked));
    }

    #[test]
    fn sending_a_build_leaves_out_its_parts_but_those_that_failed() {
        let part = "POST /v2/builds/{sum}";
        let failed = (part, Some("timeout"));
        let mut sent = did("send", &Value::Null, &[(part, None), failed, ("GET", None)]);
        remove_untraced_spans(&mut sent);
        let left = sent["spans"].as_array().unwrap().iter();
        let left: Vec<_> = left.map(|span| &span["description"]).collect();
        assert_eq!(left, [part, "GET"]);
    }

    #[test]
    fn everything_says_which_run_it_is_from_and_every_span_where() {
        let mut sent = did("start", &json!({}), &[("git diff", None)]);
        complete("transaction", &mut sent);
        for data in [
            &sent["contexts"]["trace"]["data"],
            &sent["spans"][0]["data"],
        ] {
            assert_eq!(data["service.name"], "mehd");
            assert_eq!(data["os.name"], system());
            assert_eq!(data["session.id"], *SESSION);
        }
        let mut error = json!({"contexts": {FIELDS: {THREAD: "01M"}}});
        complete("event", &mut error);
        let tags = json!({"session.id": *SESSION, THREAD: "01M"});
        assert_eq!(error["tags"], tags);
        let mut log = json!({"items": [{"attributes": {}}]});
        complete("log", &mut log);
        let session = &log["items"][0]["attributes"]["session.id"]["value"];
        assert_eq!(*session, *SESSION);
    }

    #[test]
    fn a_trace_links_to_the_one_before_it_only_when_that_is_one() {
        let (trace, span) = ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331");
        let linked = |previous: &str| {
            let mut sent = did("invoke_agent", &json!({PREVIOUS: previous}), &[]);
            complete("transaction", &mut sent);
            sent["contexts"]["trace"].take()
        };
        let its = linked(&format!("{trace}-{span}-1"));
        assert_eq!(its["links"][0]["trace_id"], trace);
        assert_eq!(its["links"][0]["span_id"], span);
        let kind = &its["links"][0]["attributes"]["sentry.link.type"];
        assert_eq!(kind, "previous_trace");
        for nonsense in ["", "secret-plan-1", "secret"] {
            let its = linked(nonsense);
            assert!(its["links"].is_null() && its["data"][PREVIOUS].is_null());
        }
    }
}
