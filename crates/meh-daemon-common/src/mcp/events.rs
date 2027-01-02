use super::{Cause, LARGEST_ANSWER, Refusal, TOO_LARGE, header_mapping};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value, json};
use std::collections::BTreeMap;

const LONGEST_NAME: usize = 80;
pub const EVENTS: &str = "io.modelcontextprotocol/events";
pub const LIST: &str = "events/list";
pub const POLL: &str = "events/poll";
pub const SUBSCRIBE: &str = "events/subscribe";
pub const UNSUBSCRIBE: &str = "events/unsubscribe";

pub const NOT_FOUND: i64 = -32023;
pub const FORBIDDEN: i64 = -32024;
pub const RESOURCE_EXHAUSTED: i64 = -32025;
pub const UNSUPPORTED: i64 = -32026;
pub const CALLBACK_FAILED: i64 = -32027;

const MOST_PAGES: usize = 100;
const MOST_LISTED: usize = 1000;
const LARGEST_WHOLE: f64 = 9_007_199_254_740_992.0;

pub fn are_served(hello: &Value) -> bool {
    hello["capabilities"]["extensions"][EVENTS].is_object()
}

pub(super) fn is_a_code_of_events(code: i64) -> bool {
    (CALLBACK_FAILED..=NOT_FOUND).contains(&code)
}

pub(super) fn is_about_an_event(method: &str) -> bool {
    matches!(method, POLL | SUBSCRIBE | UNSUBSCRIBE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Poll,
    Push,
    Webhook,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDescriptor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub delivery: Vec<Delivery>,
    #[serde(default)]
    pub input_schema: Value,
}

impl EventDescriptor {
    pub fn read(entry: Value) -> Result<Self, String> {
        let event: Self = serde_json::from_value(entry).map_err(|error| error.to_string())?;
        if event.name.is_empty() {
            return Err("it has no name".to_owned());
        }
        header_mapping::check(&event.as_tool())?;
        Ok(event)
    }

    pub fn can_be_polled(&self) -> bool {
        self.delivery.contains(&Delivery::Poll)
    }

    pub fn has_webhooks(&self) -> bool {
        self.delivery.contains(&Delivery::Webhook)
    }

    pub fn display_name(&self) -> String {
        let in_a_line = |text: &str| {
            let words: Vec<_> = text.split_whitespace().collect();
            let line: String = words.join(" ").chars().take(LONGEST_NAME).collect();
            line
        };
        let title = in_a_line(self.title.as_deref().unwrap_or_default());
        match title.is_empty() {
            true => in_a_line(&self.name),
            false => title,
        }
    }

    pub(super) fn as_tool(&self) -> Value {
        json!({"name": self.name, "inputSchema": self.input_schema})
    }
}

#[derive(Default)]
pub(super) struct Listing {
    events: Vec<EventDescriptor>,
    size: usize,
    pages: usize,
}

impl Listing {
    pub fn reads(&mut self, mut page: Value) -> Result<Option<Value>, Refusal> {
        self.pages += 1;
        if let Value::Array(more) = page["events"].take() {
            let sizes = more.iter().map(|entry| entry.to_string().len());
            self.size += sizes.sum::<usize>();
            if self.size > LARGEST_ANSWER {
                return Err(TOO_LARGE.into());
            }
            for entry in more {
                let name = entry["name"].clone();
                match EventDescriptor::read(entry) {
                    Ok(event) if self.events.iter().all(|its| its.name != event.name) => {
                        self.events.push(event);
                    }
                    Ok(_) => {}
                    Err(why) => tracing::warn!(
                        target: meh_telemetry::OTHERS,
                        "an event is left out, {name}: {why}"
                    ),
                }
            }
        }
        let has_room = self.pages < MOST_PAGES && self.events.len() < MOST_LISTED;
        let cursor = page["nextCursor"].take();
        Ok((has_room && cursor.is_string()).then(|| json!({"cursor": cursor})))
    }

    pub fn ends(mut self) -> Vec<EventDescriptor> {
        self.events.truncate(MOST_LISTED);
        self.events
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollRequest {
    pub name: String,
    pub arguments: Value,
    pub cursor: Option<String>,
    pub max_events: u32,
}

impl PollRequest {
    pub fn params(&self) -> Value {
        serde_json::to_value(self).expect("it's only text and JSON")
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventOccurrence {
    pub event_id: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollResult {
    pub events: Vec<EventOccurrence>,
    pub cursor: Option<String>,
    pub truncated: bool,
    pub has_more: bool,
    pub next_poll_ms: Option<u64>,
}

impl PollResult {
    pub fn read(mut answer: Value) -> Result<Self, Refusal> {
        let Value::Array(events) = answer["events"].take() else {
            return Err("it answered a poll without a list of events".into());
        };
        let events = events.into_iter().map(serde_json::from_value);
        let events: Result<_, _> = events.collect();
        Ok(Self {
            events: events
                .map_err(|error| format!("it sent an event that can't be read: {error}"))?,
            cursor: answer["cursor"].as_str().map(str::to_owned),
            truncated: answer["truncated"] == true,
            has_more: answer["hasMore"] == true,
            next_poll_ms: answer["nextPollMs"]
                .as_f64()
                .filter(|ms| *ms >= 0.0)
                .map(|ms| ms as u64),
        })
    }
}

#[derive(Clone, PartialEq)]
pub struct SubscribeRequest {
    pub name: String,
    pub arguments: Value,
    pub url: String,
    pub secret: String,
    pub cursor: Option<String>,
    pub ttl_ms: u64,
}

impl SubscribeRequest {
    pub fn params(&self) -> Value {
        json!({
            "name": self.name,
            "arguments": self.arguments,
            "delivery": {"mode": "webhook", "url": self.url, "secret": self.secret},
            "cursor": self.cursor,
            "ttlMs": self.ttl_ms,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnsubscribeRequest {
    pub name: String,
    pub arguments: Value,
    pub url: String,
}

impl UnsubscribeRequest {
    pub fn params(&self) -> Value {
        json!({
            "name": self.name,
            "arguments": self.arguments,
            "delivery": {"url": self.url},
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lease {
    pub expires_ms: Option<u64>,
    pub cursor: Option<String>,
    pub is_truncated: bool,
    pub failing_since_ms: Option<u64>,
}

impl Lease {
    pub fn read(answer: &Value) -> Result<Self, Refusal> {
        if !answer["id"].is_string() {
            return Err("it answered a subscription without an ID".into());
        }
        let as_ms = |at: &Value| {
            let at: Timestamp = at.as_str()?.parse().ok()?;
            Some(u64::try_from(at.as_millisecond()).unwrap_or_default())
        };
        let expires_ms = match &answer["refreshBefore"] {
            Value::Null => None,
            at => Some(as_ms(at).ok_or("it answered a subscription without a valid end time")?),
        };
        Ok(Self {
            expires_ms,
            failing_since_ms: as_ms(&answer["deliveryStatus"]["failedSince"]),
            cursor: answer["cursor"].as_str().map(str::to_owned),
            is_truncated: answer["truncated"] == true,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebhookMessage {
    Event {
        event: EventOccurrence,
        cursor: Option<String>,
    },
    Gap {
        cursor: Option<String>,
    },
    Terminated,
    Verification {
        challenge: String,
    },
    Unknown,
}

impl WebhookMessage {
    pub fn read(body: &[u8]) -> Result<Self, serde_json::Error> {
        let body: Value = serde_json::from_slice(body)?;
        let text = |name: &str| body[name].as_str().map(str::to_owned);
        Ok(match text("type").as_deref() {
            None => Self::Event {
                cursor: text("cursor"),
                event: serde_json::from_value(body)?,
            },
            Some("gap") => Self::Gap {
                cursor: text("cursor"),
            },
            Some("terminated") => Self::Terminated,
            Some("verification") => Self::Verification {
                challenge: text("challenge").unwrap_or_default(),
            },
            Some(_) => Self::Unknown,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollError {
    AccessLost,
    EventGone,
    ContractChanged,
    Temporary,
}

impl PollError {
    pub fn of(why: &Refusal) -> Self {
        match why.code {
            FORBIDDEN => Self::AccessLost,
            NOT_FOUND | crate::rpc::NO_METHOD => Self::EventGone,
            UNSUPPORTED | crate::rpc::INVALID_PARAMS if why.cause == Cause::Answered => {
                Self::ContractChanged
            }
            _ => Self::Temporary,
        }
    }
}

pub fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(all) => {
            let sorted: BTreeMap<_, _> = all.iter().collect();
            let sorted = sorted.into_iter();
            Value::Object(
                sorted
                    .map(|(key, its)| (key.clone(), canonical_json(its)))
                    .collect::<Map<_, _>>(),
            )
        }
        Value::Array(all) => all.iter().map(canonical_json).collect(),
        Value::Number(number) => Value::Number(canonical_number(number)),
        other => other.clone(),
    }
}

fn canonical_number(number: &Number) -> Number {
    let whole = number
        .as_f64()
        .filter(|it| number.is_f64() && it.fract() == 0.0 && it.abs() < LARGEST_WHOLE);
    whole.map_or_else(|| number.clone(), |it| (it as i64).into())
}

#[cfg(test)]
mod tests;
