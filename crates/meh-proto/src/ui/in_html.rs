use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const LONGEST_MESSAGE: usize = 64 * 1024;
pub const LARGEST_KEPT: usize = 4 * 1024;
pub const MOST_CALLS: usize = 16;
pub const NO_ACTIONS: &str = "Only a thread's panel has actions";
pub const NOT_OURS: &str = "This page wasn't given that thread";
pub const NO_THREADS: &str = "This page wasn't given any threads";

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "to", rename_all = "snake_case", deny_unknown_fields)]
pub enum Leads {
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "call", rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewSays {
    Open {
        id: u64,
        leads: Leads,
    },
    Act {
        id: u64,
        does: String,
        #[serde(
            default,
            deserialize_with = "that_is_there",
            skip_serializing_if = "Option::is_none"
        )]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        about: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        confirm: Option<String>,
    },
    Details {
        id: u64,
        thread: String,
    },
    Keep {
        #[serde(
            default,
            deserialize_with = "that_is_there",
            skip_serializing_if = "Option::is_none"
        )]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        value: Option<Value>,
    },
    Key {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    Released {
        key: String,
    },
    Pressed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "tell", rename_all = "snake_case")]
pub enum ViewHears {
    Draws {
        #[serde(
            default,
            deserialize_with = "that_is_there",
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
    Looks {
        theme: Theme,
        style: BTreeMap<String, String>,
    },
    Answers {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        result: Option<Value>,
    },
    Fails {
        id: u64,
        why: String,
    },
}

impl ViewSays {
    pub fn read(said: &str) -> Result<Self, String> {
        if said.len() > LONGEST_MESSAGE {
            return Err("That's too big".to_owned());
        }
        let says: Self = serde_json::from_str(said).map_err(|error| error.to_string())?;
        match says.mistake() {
            Some(mistake) => Err(mistake.to_owned()),
            None => Ok(says),
        }
    }

    fn mistake(&self) -> Option<&'static str> {
        match self {
            Self::Keep { value: Some(value) } => {
                let size = serde_json::to_vec(value).map_or(usize::MAX, |its| its.len());
                (size > LARGEST_KEPT).then_some("keep can have 4 KB at most")
            }
            _ => None,
        }
    }

    pub fn id_of(said: &str) -> Option<u64> {
        #[derive(Deserialize)]
        struct Its {
            id: u64,
        }
        let its = serde_json::from_str::<Its>(said).ok()?;
        Some(its.id)
    }
}

#[cfg(feature = "schema")]
pub fn schema() -> Value {
    crate::schema::written::<ViewSays>("What a page and its host say to each other", |generator| {
        generator.subschema_for::<ViewHears>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(said: &Value) -> Result<ViewSays, String> {
        ViewSays::read(&said.to_string())
    }

    #[test]
    fn a_page_can_say_only_what_there_is_a_word_for() {
        for fine in [
            json!({"call": "open", "id": 1, "leads": {"to": "at", "at": null, "replace": true}}),
            json!({"call": "open", "id": 1, "leads": {"to": "thread", "thread": "a"}}),
            json!({"call": "open", "id": 1, "leads": {"to": "link", "link": "https://a.dev"}}),
            json!({"call": "act", "id": 2, "does": "asks", "about": null, "confirm": "Ask?"}),
            json!({"call": "details", "id": 3, "thread": "a"}),
            json!({"call": "keep"}),
            json!({"call": "keep", "value": {"x": 1}}),
            json!({"call": "pressed"}),
        ] {
            let says = read(&fine).unwrap();
            let again = serde_json::to_string(&says).unwrap();
            assert_eq!(ViewSays::read(&again), Ok(says), "{fine}");
        }
        for wrong in [
            json!({}),
            json!([]),
            json!({"call": "app", "id": 1}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "ui/open-link"}),
            json!({"call": "open", "id": "1", "leads": {"to": "at", "at": 1}}),
            json!({"call": "open", "id": -1, "leads": {"to": "at", "at": 1}}),
            json!({"call": "open", "id": 1, "leads": {"to": "at"}}),
            json!({"call": "open", "id": 1, "leads": {"to": "panel", "panel": "files"}}),
            json!({"call": "open", "id": 1, "leads": {"to": "thread", "thread": "a", "link": "b"}}),
            json!({"call": "open", "leads": {"to": "at", "at": 1}}),
            json!({"call": "act", "id": 1, "does": {"does": "asks"}}),
            json!({"call": "act", "id": 1, "does": "asks", "from": "another"}),
            json!({"call": "act", "id": 1, "does": "asks", "confirm": true}),
            json!({"call": "keep", "value": "a".repeat(LARGEST_KEPT)}),
            json!({"call": "act", "id": 1, "does": "asks", "about": "a".repeat(LONGEST_MESSAGE)}),
        ] {
            assert!(read(&wrong).is_err(), "{wrong:.200}");
        }
    }
}
