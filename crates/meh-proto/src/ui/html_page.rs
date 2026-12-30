use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
pub const MAX_STATE_BYTES: usize = 4 * 1024;
pub const MAX_PROMPT_CHARS: usize = 20_000;
pub const MAX_PROMPT_BYTES: usize = 48 * 1024;
pub const MAX_SOURCE_LEN: usize = 128;
pub const MAX_PENDING_REQUESTS: usize = 16;
pub const NO_ACTIONS: &str = "Only a thread's panel has actions";
pub const NO_USER_ACTIVATION: &str = "It needs a click or a key";
pub const UNKNOWN_THREAD: &str = "This page wasn't given that thread";
pub const NO_THREADS: &str = "This page wasn't given any threads";

fn present_value<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Desktop,
    Mobile,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OpenTarget {
    At {
        #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
        at: Value,
        #[serde(default)]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
        replace: bool,
    },
    Thread {
        thread: String,
    },
    Link {
        link: String,
    },
    Prompt {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        source: Option<String>,
        #[serde(default)]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
        user_activation: bool,
    },
}

pub fn sanitize_prompt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                '\n'
            }
            c => c,
        };
        if is_stripped_prompt_char(c) {
            continue;
        }
        out.push(c);
    }
    out
}

pub fn is_hidden_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
            | '\u{200B}'..='\u{200D}'
            | '\u{FEFF}'
            | '\u{2060}'..='\u{2064}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

fn is_stripped_prompt_char(c: char) -> bool {
    (c.is_ascii_control() && c != '\n' && c != '\t') || is_hidden_format_char(c)
}

pub fn is_valid_prompt_source(source: &str) -> bool {
    let trimmed = source.trim();
    !trimmed.is_empty()
        && source.chars().count() <= MAX_SOURCE_LEN
        && !source.chars().any(char::is_control)
}

pub fn validate_prompt(text: &str, source: Option<&str>) -> Option<&'static str> {
    if text.trim().is_empty() {
        return Some("the prompt can't be empty");
    }
    if text.len() > MAX_PROMPT_BYTES || text.chars().count() > MAX_PROMPT_CHARS {
        return Some("the prompt is too big");
    }
    if source.is_some_and(|source| !is_valid_prompt_source(source)) {
        return Some("the prompt source isn't valid");
    }
    None
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PageRequest {
    Open {
        id: u64,
        target: OpenTarget,
    },
    RunAction {
        id: u64,
        name: String,
        #[serde(
            default,
            deserialize_with = "present_value",
            skip_serializing_if = "Option::is_none"
        )]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        about: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        confirm: Option<String>,
        #[serde(default)]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
        user_activation: bool,
    },
    ThreadDetails {
        id: u64,
        thread: String,
    },
    Copy {
        id: u64,
        text: String,
    },
    Refresh {
        id: u64,
    },
    SetState {
        #[serde(
            default,
            deserialize_with = "present_value",
            skip_serializing_if = "Option::is_none"
        )]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        value: Option<Value>,
    },
    KeyDown {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    KeyUp {
        key: String,
    },
    PointerDown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageEvent {
    Render {
        #[serde(
            default,
            deserialize_with = "present_value",
            skip_serializing_if = "Option::is_none"
        )]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        at: Option<Value>,
        #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
        data: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        threads: Option<Value>,
    },
    ThemeChanged {
        theme: Theme,
        style: BTreeMap<String, String>,
    },
    Resolved {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        result: Option<Value>,
    },
    Rejected {
        id: u64,
        reason: String,
    },
}

impl PageRequest {
    pub fn parse(message: &str) -> Result<Self, String> {
        if message.len() > MAX_MESSAGE_BYTES {
            return Err("That's too big".to_owned());
        }
        let request: Self = serde_json::from_str(message).map_err(|error| error.to_string())?;
        match request.problem() {
            Some(problem) => Err(problem.to_owned()),
            None => Ok(request),
        }
    }

    fn problem(&self) -> Option<&'static str> {
        match self {
            Self::SetState { value: Some(value) } => {
                let size = serde_json::to_vec(value).map_or(usize::MAX, |json| json.len());
                (size > MAX_STATE_BYTES).then_some("the state can have 4 KB at most")
            }
            Self::Open {
                target: OpenTarget::Prompt { text, source, .. },
                ..
            } => validate_prompt(text, source.as_deref()),
            _ => None,
        }
    }

    pub fn id_of(message: &str) -> Option<u64> {
        #[derive(Deserialize)]
        struct WithId {
            id: u64,
        }
        let request = serde_json::from_str::<WithId>(message).ok()?;
        Some(request.id)
    }
}

#[cfg(feature = "schema")]
pub fn schema() -> Value {
    crate::schema::written::<PageRequest>("The messages between a page and its host", |generator| {
        generator.subschema_for::<PageEvent>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(message: &Value) -> Result<PageRequest, String> {
        PageRequest::parse(&message.to_string())
    }

    #[test]
    fn only_known_requests_are_parsed() {
        for valid in [
            json!({"type": "open", "id": 1, "target": {"kind": "at", "at": null, "replace": true}}),
            json!({"type": "open", "id": 1, "target": {"kind": "thread", "thread": "a"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "link", "link": "https://a.dev"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "source": "sentry:web", "user_activation": true}}),
            json!({"type": "run_action", "id": 2, "name": "asks", "about": null, "confirm": "Ask?", "user_activation": true}),
            json!({"type": "thread_details", "id": 3, "thread": "a"}),
            json!({"type": "copy", "id": 4, "text": "hello"}),
            json!({"type": "refresh", "id": 5}),
            json!({"type": "set_state"}),
            json!({"type": "set_state", "value": {"x": 1}}),
            json!({"type": "pointer_down"}),
        ] {
            let request = parse(&valid).unwrap();
            let again = serde_json::to_string(&request).unwrap();
            assert_eq!(PageRequest::parse(&again), Ok(request), "{valid}");
        }
        for invalid in [
            json!({}),
            json!([]),
            json!({"type": "app", "id": 1}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "ui/open-link"}),
            json!({"type": "open", "id": "1", "target": {"kind": "at", "at": 1}}),
            json!({"type": "open", "id": -1, "target": {"kind": "at", "at": 1}}),
            json!({"type": "open", "id": 1, "target": {"kind": "at"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "panel", "panel": "files"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": ""}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "   \n\t "}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "a".repeat(MAX_PROMPT_CHARS + 1)}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "é".repeat(MAX_PROMPT_BYTES / 2 + 1)}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "source": ""}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "source": "   "}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "source": "a".repeat(MAX_SOURCE_LEN + 1)}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "source": "a\nb"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "source": "a\u{0000}b"}}),
            json!({"type": "open", "id": 1, "target": {"kind": "prompt", "text": "Fix it", "extra": 1}}),
            json!({"type": "open", "id": 1, "target": {"kind": "thread", "thread": "a", "link": "b"}}),
            json!({"type": "open", "target": {"kind": "at", "at": 1}}),
            json!({"type": "run_action", "id": 1, "name": {"name": "asks"}}),
            json!({"type": "run_action", "id": 1, "name": "asks", "from": "another"}),
            json!({"type": "run_action", "id": 1, "name": "asks", "confirm": true}),
            json!({"type": "copy", "id": 1}),
            json!({"type": "copy", "id": 1, "text": 123}),
            json!({"type": "copy", "text": "a"}),
            json!({"type": "refresh"}),
            json!({"type": "refresh", "id": 1, "extra": true}),
            json!({"type": "set_state", "value": "a".repeat(MAX_STATE_BYTES)}),
            json!({"type": "run_action", "id": 1, "name": "asks", "about": "a".repeat(MAX_MESSAGE_BYTES)}),
        ] {
            assert!(parse(&invalid).is_err(), "{invalid:.200}");
        }
    }

    #[test]
    fn sanitize_prompt_keeps_xml_fences_and_strips_hidden_controls() {
        let raw = concat!(
            "<sentry_data>\r\n",
            "\tError: \u{0000}\u{0007}\u{001B}\u{007F}boom\r",
            "\u{202E}bidi\u{2066}\u{2069}\u{200E}\u{200F}\u{061C}",
            "\u{200B}\u{200C}\u{200D}\u{FEFF}\u{2060}\u{2064}\u{E0001}\u{E007F}",
            "ok\n</sentry_data>"
        );
        assert_eq!(
            sanitize_prompt(raw),
            "<sentry_data>\n\tError: boom\nbidiok\n</sentry_data>"
        );
        assert_eq!(sanitize_prompt("\u{200B}\u{202E}\u{FEFF}\u{0000}"), "");
    }
}
