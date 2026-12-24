use crate::{Uuid, trace::nobody_in};
use serde_json::{Value, json};
use std::sync::{LazyLock, RwLock};

const SLOW_S: f64 = 0.5;
const TIMED_BY_WHATS_INSIDE: f64 = f64::INFINITY;
const LIMITS: [(&str, f64); 12] = [
    ("DrewScreen", TIMED_BY_WHATS_INSIDE),
    ("connect", 2.0),
    ("give the gateway a newer mehd", TIMED_BY_WHATS_INSIDE),
    ("hand out a build", TIMED_BY_WHATS_INSIDE),
    ("open app", TIMED_BY_WHATS_INSIDE),
    ("open window", 2.0),
    ("send message", TIMED_BY_WHATS_INSIDE),
    ("speech", TIMED_BY_WHATS_INSIDE),
    ("start thread", TIMED_BY_WHATS_INSIDE),
    ("wait for the agent", 10.0),
    ("thread/drew_screen", TIMED_BY_WHATS_INSIDE),
    ("worker/take_build", TIMED_BY_WHATS_INSIDE),
];
const PARTS_OF_A_BUILD: [&str; 2] = ["GiveBuildPart", "worker/take_part"];
const WAIT_FOR_NEWS: [&str; 5] = [
    "ListScreens",
    "WaitForViews",
    "WatchFolder",
    "thread/see_screens",
    "thread/watch_folder",
];
const ANSWERS: [&str; 5] = ["401", "404", "426", "cancelled", LEFT];
pub const LEFT: &str = "left";
pub const UNSEEN: &str = "unseen";

pub fn waits_for_news(request: &str) -> bool {
    WAIT_FOR_NEWS.contains(&request)
}

const PREVIOUS: &str = "sentry.previous_trace";
const THREAD: &str = "gen_ai.conversation.id";
const FIELDS: &str = "Rust Tracing Fields";

static WAY: RwLock<Option<&'static str>> = RwLock::new(None);
static SESSION: LazyLock<String> = LazyLock::new(|| Uuid::new_v4().simple().to_string());

pub fn reaches_its_gateway_by(way: &'static str) {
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
        "log" => {
            for log in body["items"].as_array_mut().into_iter().flatten() {
                for (name, value) in place() {
                    log["attributes"][name] = json!({"value": value, "type": "string"});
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

fn seconds(time: &Value) -> Option<f64> {
    let written = || time.as_str()?.parse::<jiff::Timestamp>().ok();
    time.as_f64()
        .or_else(|| Some(written()?.as_duration().as_secs_f64()))
}

struct Part<'a> {
    names: [&'a str; 2],
    data: &'a Value,
    took: Option<f64>,
}

impl<'a> Part<'a> {
    fn of(name: &'a Value, data: &'a Value, times: &Value) -> Self {
        let took = seconds(&times["timestamp"]).zip(seconds(&times["start_timestamp"]));
        Self {
            names: [name, &data["rpc.method"]].map(|name| name.as_str().unwrap_or_default()),
            data,
            took: took.map(|(end, start)| end - start),
        }
    }

    fn has_failed(&self) -> bool {
        match &self.data["error.type"] {
            Value::Null => false,
            Value::String(kind) => !ANSWERS.contains(&kind.as_str()),
            _ => true,
        }
    }

    fn is_part_of_a_build(&self) -> bool {
        self.names
            .iter()
            .any(|name| PARTS_OF_A_BUILD.contains(name))
    }

    fn is_slow(&self) -> bool {
        if self.is_part_of_a_build() || self.names.iter().any(|name| waits_for_news(name)) {
            return false;
        }
        let own = LIMITS.iter().find(|(name, _)| self.names.contains(name));
        let limit = own.map_or(SLOW_S, |(_, limit)| *limit);
        self.took.is_none_or(|took| took >= limit)
    }
}

fn is_an_agents(transaction: &Value) -> bool {
    let op = transaction["contexts"]["trace"]["op"].as_str();
    op.is_some_and(|op| op.starts_with("gen_ai.") || op.starts_with("mcp."))
}

fn is_a_try_while_its_gateway_is_away(transaction: &Value) -> bool {
    let trace = &transaction["contexts"]["trace"];
    trace["op"] == "http.client" && trace["data"]["error.type"] == "connection_error"
}

fn is_unseen(transaction: &Value) -> bool {
    transaction["contexts"]["trace"]["data"]["error.type"] == UNSEEN
}

pub(crate) fn is_worth_telling(transaction: &mut Value) -> bool {
    if is_an_agents(transaction) {
        return true;
    }
    if is_a_try_while_its_gateway_is_away(transaction) || is_unseen(transaction) {
        return false;
    }
    let inside = |span: &Value| {
        let part = Part::of(&span["description"], &span["data"], span);
        (part.has_failed(), part.is_slow(), part.is_part_of_a_build())
    };
    if let Some(spans) = transaction["spans"].as_array_mut() {
        spans.retain(|span| !matches!(inside(span), (false, _, true)));
    }
    let data = &transaction["contexts"]["trace"]["data"];
    let whole = Part::of(&transaction["transaction"], data, transaction);
    let mut spans = transaction["spans"].as_array().into_iter().flatten();
    whole.has_failed()
        || whole.is_slow()
        || spans.any(|span| matches!(inside(span), (true, ..) | (_, true, _)))
}

pub(crate) fn only_what_happened(log: &mut Value) -> bool {
    let Some(items) = log["items"].as_array_mut() else {
        return false;
    };
    items.retain(crate::happened::is_one);
    !items.is_empty()
}

pub(crate) fn whose(log: &mut Value, install: Uuid) {
    let user = json!({"value": install, "type": "string"});
    for item in log["items"].as_array_mut().into_iter().flatten() {
        item["attributes"]["user.id"] = user.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: f64) -> String {
        let time = jiff::SignedDuration::from_secs_f64(seconds);
        jiff::Timestamp::from_duration(time).unwrap().to_string()
    }

    fn did(name: &str, took: f64, data: &Value, inside: &[(&str, f64, Option<&str>)]) -> Value {
        let spans = inside.iter().map(|(name, took, error)| {
            json!({
                "description": name, "start_timestamp": 0.0, "timestamp": at(*took),
                "data": {"error.type": error},
            })
        });
        json!({
            "transaction": name,
            "start_timestamp": 0.0, "timestamp": at(took),
            "tags": {"service.name": "mehd"},
            "contexts": {"trace": {"op": "http.server", "data": data}},
            "spans": spans.collect::<Vec<_>>(),
        })
    }

    fn is_told(mut it: Value) -> bool {
        is_worth_telling(&mut it)
    }

    #[test]
    fn a_trace_is_told_when_something_was_slow_or_failed() {
        for (took, error, expected) in [
            (0.1, None, false),
            (0.7, None, true),
            (0.1, Some("503"), true),
            (0.1, Some("refused"), true),
            (0.1, Some("404"), false),
            (0.1, Some("cancelled"), false),
            (0.9, Some("cancelled"), true),
            (0.1, Some(LEFT), false),
            (9.0, Some(UNSEEN), false),
        ] {
            let it = did("open thread", took, &json!({"error.type": error}), &[]);
            assert_eq!(is_told(it), expected, "{took} {error:?}");
        }
    }

    #[test]
    fn what_takes_long_by_nature_is_told_for_what_happened_inside() {
        let send = |inside: &[_]| is_told(did("send message", 9.0, &Value::Null, inside));
        assert!(!send(&[
            ("POST", 0.1, None),
            ("wait for the agent", 8.9, None)
        ]));
        assert!(send(&[
            ("POST", 0.1, None),
            ("wait for the agent", 11.0, None)
        ]));
        assert!(send(&[("POST", 0.8, None)]));
        assert!(send(&[("POST", 0.1, Some("timeout"))]));
    }

    #[test]
    fn trying_again_while_the_gateway_is_away_isnt_told_unless_somebody_waited() {
        let error = Some("connection_error");
        let mut alone = did("POST", 6.0, &json!({"error.type": error}), &[]);
        alone["contexts"]["trace"]["op"] = "http.client".into();
        assert!(!is_told(alone));
        assert!(is_told(did(
            "send message",
            6.0,
            &Value::Null,
            &[("POST", 6.0, error)]
        )));
    }

    #[test]
    fn an_agents_turn_is_always_told() {
        for op in ["gen_ai.invoke_agent", "gen_ai.execute_tool", "mcp.server"] {
            let mut it = did("invoke_agent Codex", 0.1, &Value::Null, &[]);
            it["contexts"]["trace"]["op"] = op.into();
            assert!(is_told(it), "{op}");
        }
    }

    #[test]
    fn a_build_is_told_only_when_sending_it_failed_and_then_by_the_parts_that_did() {
        for (sending, part) in [
            ("give the gateway a newer mehd", "GiveBuildPart"),
            ("hand out a build", "worker/take_part"),
        ] {
            let of_a_part = json!({"rpc.method": part});
            let sends = |parts: &[_]| {
                let mut it = did(sending, 60.0, &Value::Null, parts);
                for span in it["spans"].as_array_mut().unwrap() {
                    span["data"]["rpc.method"] = part.into();
                }
                it
            };
            assert!(!is_told(sends(&[("POST", 9.0, None)])), "{sending}");
            assert!(!is_told(did("POST", 9.0, &of_a_part, &[])), "{part}");
            let mut failed = sends(&[("POST", 9.0, None), ("POST", 0.2, Some("timeout"))]);
            assert!(is_worth_telling(&mut failed));
            assert_eq!(failed["spans"].as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn waiting_for_news_isnt_slow_but_what_it_did_meanwhile_can_be() {
        for request in WAIT_FOR_NEWS {
            let data = json!({"rpc.method": request});
            assert!(!is_told(did("POST", 25.0, &data, &[])), "{request}");
            assert!(!is_told(did(request, 25.0, &Value::Null, &[])));
            let inside = [("git diff", 0.9, None)];
            assert!(is_told(did("POST", 25.0, &data, &inside)), "{request}");
        }
    }

    #[test]
    fn everything_says_which_run_it_is_from_and_every_span_where() {
        let mut sent = did("start", 1.0, &json!({}), &[("git diff", 0.1, None)]);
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
            let mut sent = did("invoke_agent", 1.0, &json!({PREVIOUS: previous}), &[]);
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
