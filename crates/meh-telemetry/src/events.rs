use crate::envelope_enrich::LEFT;
use sentry::{
    Hub,
    protocol::{Log, LogLevel, Map},
};
use serde_json::Value;
use std::time::{Duration, SystemTime};

pub(crate) const NAME: &str = "event.name";

pub(crate) const EVENTS: [&str; 13] = [
    "lose the gateway",
    "open app",
    "open block",
    "open page",
    "open panel",
    "open search",
    "open thread",
    "reach the gateway",
    "send message",
    "start mehd",
    "start thread",
    "stop mehd",
    "update mehd",
];

#[must_use]
pub struct TelemetryEvent {
    name: &'static str,
    about: Map<String, Value>,
}

pub fn event(name: &'static str) -> TelemetryEvent {
    debug_assert!(EVENTS.contains(&name), "{name} isn't in EVENTS");
    TelemetryEvent {
        name,
        about: Map::new(),
    }
}

impl TelemetryEvent {
    pub fn with(mut self, name: &'static str, value: impl Into<Value>) -> Self {
        let value = value.into();
        if !value.is_null() && value != "" {
            self.about.insert(name.to_owned(), value);
        }
        self
    }

    pub fn took(self, took: Duration) -> Self {
        self.with("meh.took_ms", took.as_secs_f64() * 1000.0)
    }

    pub fn in_thread(self, thread: impl ToString) -> Self {
        self.with("meh.thread", thread.to_string())
    }

    pub fn tell(mut self) {
        let level = match self.about.get("error.type").and_then(Value::as_str) {
            None | Some("cancelled" | LEFT) => LogLevel::Info,
            Some(_) => LogLevel::Warn,
        };
        self.about.insert(NAME.to_owned(), self.name.into());
        let about = self.about.into_iter();
        Hub::current().capture_log(Log {
            level,
            body: self.name.to_owned(),
            trace_id: None,
            timestamp: SystemTime::now(),
            severity_number: None,
            attributes: about.map(|(name, value)| (name, value.into())).collect(),
        });
    }
}

pub(crate) fn is_one(log: &Value) -> bool {
    let name = log["attributes"][NAME]["value"].as_str();
    name.is_some_and(|name| EVENTS.contains(&name))
}
