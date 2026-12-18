use crate::{
    holds::Held, names::Names, on_page::OnPage, outbox::Item, said::BlockRef, said::Place,
    subthreads,
};
use meh_proto::{
    content::Block,
    event::{Event, Live, Step},
    id::{QuestionId, ThreadId},
    pr::PrCard,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Desktop,
    Mobile,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub platform: Platform,
    pub has_panel: bool,
    pub has_settings: bool,
    pub is_rounded: bool,
    pub frames: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AppReply {
    Result(#[cfg_attr(test, ts(type = "unknown"))] Value),
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Answering {
    pub question: QuestionId,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Tell"))]
#[serde(
    tag = "tell",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Tells<'a> {
    Start {
        token: &'a str,
        host: &'a Host,
        theme: Theme,
        pace: f32,
        names: &'a Names,
    },
    Load {
        thread: ThreadId,
        summary: &'a OnPage,
        events: &'a [Event],
        place: Option<&'a Place>,
        sending: &'a [Item<'a>],
    },
    Only {
        thread: ThreadId,
        at: BlockRef,
        block: &'a Block,
    },
    Append {
        event: &'a Event,
        summary: &'a OnPage,
    },
    Older {
        events: &'a [Event],
    },
    Turn {
        seq: u64,
        events: Option<&'a [Event]>,
    },
    Step {
        seq: u64,
        step: Option<&'a Step>,
    },
    Live {
        live: &'a Live,
    },
    Summary {
        summary: &'a OnPage,
    },
    Sending {
        messages: &'a [Item<'a>],
    },
    PullRequest {
        thread: ThreadId,
        card: Option<&'a PrCard>,
    },
    Subthreads {
        thread: ThreadId,
        now: &'a BTreeMap<ThreadId, subthreads::Now>,
    },
    Held {
        thread: ThreadId,
        held: Option<&'a Held>,
    },
    Theme {
        theme: Theme,
    },
    Names {
        names: &'a Names,
    },
    Computer {
        name: Option<&'a str>,
    },
    Inset {
        bottom: f32,
        joined: bool,
    },
    Choose {
        number: Option<usize>,
    },
    Answering {
        answer: Option<&'a Answering>,
    },
    Reply {
        text: &'a str,
    },
    Find {
        seq: u64,
        words: &'a [String],
    },
    Latest,
    Dismiss,
    AppReply {
        id: u64,
        reply: &'a AppReply,
    },
}

impl Tells<'_> {
    pub fn script(&self) -> Option<String> {
        match serde_json::to_string(self) {
            Ok(told) => Some(format!("meh.hear({told})")),
            Err(error) => {
                meh_telemetry::report!(error, "the conversation page couldn't be told something");
                None
            }
        }
    }
}
