use serde_json::{Map, Value, json};
use std::sync::RwLock;

const QUICK_S: f64 = 0.5;
const TIMED_AS_A_WHOLE: f64 = f64::INFINITY;
const ROUTINE: [(&str, f64); 5] = [
    ("POST /v1/challenge", QUICK_S),
    ("thread/look_in_folder", QUICK_S),
    ("thread/panels", QUICK_S),
    ("thread/watch_folder", QUICK_S),
    ("worker/take_part", TIMED_AS_A_WHOLE),
];
const PREVIOUS: &str = "sentry.previous_trace";

static WAY: RwLock<Option<&'static str>> = RwLock::new(None);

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

pub(crate) fn complete(transaction: &mut Value) {
    let service = transaction["tags"]["service.name"].clone();
    let way = WAY.read().ok().and_then(|way| *way);
    let place = [
        ("service.name", service),
        ("os.name", system().into()),
        ("meh.way", way.into()),
    ];
    let trace = &mut transaction["contexts"]["trace"];
    describe(trace, &place);
    link(trace);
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
    for (name, value) in place.iter().filter(|(_, value)| !value.is_null()) {
        data.insert((*name).to_owned(), value.clone());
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

pub(crate) fn is_worth_telling(transaction: &mut Value) -> bool {
    let name = transaction["transaction"].as_str().unwrap_or_default();
    let data = &transaction["contexts"]["trace"]["data"];
    if is_quiet(name, data, transaction) {
        return false;
    }
    if let Some(spans) = transaction["spans"].as_array_mut() {
        spans.retain(|span| {
            let name = span["description"].as_str().unwrap_or_default();
            !is_quiet(name, &span["data"], span)
        });
    }
    true
}

fn is_quiet(name: &str, data: &Value, times: &Value) -> bool {
    let method = data["rpc.method"].as_str().unwrap_or_default();
    let routine = ROUTINE.iter().find(|(it, _)| *it == name || *it == method);
    let went_wrong = data.as_object().is_some_and(has_failed);
    let time = |key: &str| times[key].as_f64();
    let took = time("timestamp").zip(time("start_timestamp"));
    let is_expected = |quick: f64| took.is_some_and(|(end, start)| end - start < quick);
    !went_wrong && routine.is_some_and(|(_, quick)| is_expected(*quick))
}

fn has_failed(data: &Map<String, Value>) -> bool {
    data.get("error.type").is_some_and(|kind| !kind.is_null())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(method: &str, took: f64, error: Option<&str>) -> Value {
        json!({
            "transaction": "POST /v1/threads/{thread}",
            "start_timestamp": 100.0, "timestamp": 100.0 + took,
            "tags": {"service.name": "mehd"},
            "contexts": {"trace": {"op": "http.server", "data": {
                "rpc.method": method, "error.type": error,
            }}},
            "spans": [],
        })
    }

    #[test]
    fn what_happens_all_the_time_is_only_told_when_it_is_slow_or_fails() {
        for (method, took, error, is_told) in [
            ("thread/panels", 0.1, None, false),
            ("thread/panels", 0.7, None, true),
            ("thread/watch_folder", 0.1, None, false),
            ("thread/look_in_folder", 0.1, None, false),
            ("thread/look_in_folder", 0.1, Some("refused"), true),
            ("thread/panels", 0.1, Some("refused"), true),
            ("worker/take_part", 0.2, None, false),
            ("worker/take_part", 9.0, None, false),
            ("worker/take_part", 40.0, Some("timeout"), true),
            ("thread/send", 0.1, None, true),
        ] {
            let told = is_worth_telling(&mut asked(method, took, error));
            assert_eq!(told, is_told, "{method} {took} {error:?}");
        }
    }

    #[test]
    fn sending_a_build_is_one_span_and_the_parts_that_failed() {
        let part = |took: f64, error: Option<&str>| {
            json!({
                "description": "POST /v1/workers/{worker}",
                "start_timestamp": 1.0, "timestamp": 1.0 + took,
                "data": {"rpc.method": "worker/take_part", "error.type": error},
            })
        };
        let mut sent = asked("", 60.0, None);
        sent["transaction"] = "send build".into();
        sent["spans"] = json!([part(0.1, None), part(9.0, None), part(0.2, Some("refused"))]);
        assert!(is_worth_telling(&mut sent));
        assert_eq!(sent["spans"], json!([part(0.2, Some("refused"))]));
    }

    #[test]
    fn every_span_says_which_program_and_system_it_ran_on() {
        let mut sent = asked("thread/send", 0.1, None);
        sent["spans"] = json!([{"description": "git diff"}]);
        complete(&mut sent);
        for data in [
            &sent["contexts"]["trace"]["data"],
            &sent["spans"][0]["data"],
        ] {
            assert_eq!(data["service.name"], "mehd");
            assert_eq!(data["os.name"], system());
        }
    }

    #[test]
    fn a_trace_links_to_the_one_before_it_only_when_that_is_one() {
        let (trace, span) = ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331");
        let linked = |previous: &str| {
            let mut sent = asked("", 1.0, None);
            sent["contexts"]["trace"]["data"][PREVIOUS] = previous.into();
            complete(&mut sent);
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
