use crate::{
    mcp::{Answer, Hidden},
    now_ms,
};
use meh_link::{
    api::calls::{Call, LONGEST_ERROR, LONGEST_TOOL},
    seen,
};
use meh_proto::id::ThreadId;
use serde_json::Value;
use std::time::Instant;

pub const LOOK_IN_SETTINGS: &str = ". What it printed is in Settings, under Connectors";
const STOPPED: &str = "It was stopped before it answered";

pub struct Calling<Keeps: Fn(&Call)> {
    thread: ThreadId,
    tool: String,
    pub hidden: Hidden,
    at_ms: u64,
    began: Instant,
    has_ended: bool,
    keeps: Keeps,
}

impl<Keeps: Fn(&Call)> Calling<Keeps> {
    pub fn begins(thread: ThreadId, params: &Value, hidden: Hidden, keeps: Keeps) -> Self {
        Self {
            thread,
            tool: params["name"].as_str().unwrap_or_default().to_owned(),
            hidden,
            at_ms: now_ms(),
            began: Instant::now(),
            has_ended: false,
            keeps,
        }
    }

    pub fn ends(mut self, answer: &Answer) {
        self.has_ended = true;
        self.keep(match answer {
            Ok(result) if result["isError"] == true => Some(what_it_says(result)),
            Ok(_) => None,
            Err(why) => {
                let why = &why.message;
                let why = why.strip_suffix(LOOK_IN_SETTINGS).unwrap_or(why);
                Some(why.to_owned())
            }
        });
    }

    fn keep(&self, error: Option<String>) {
        let clean = |text: &str, most| {
            let start = self.hidden.out_of_at_most(text, most);
            seen::on_one_line(&start.text)
        };
        (self.keeps)(&Call {
            thread: self.thread,
            tool: clean(&self.tool, LONGEST_TOOL),
            at_ms: self.at_ms,
            took_ms: self.began.elapsed().as_millis() as u64,
            error: error.map(|error| clean(&error, LONGEST_ERROR)),
        });
    }
}

impl<Keeps: Fn(&Call)> Drop for Calling<Keeps> {
    fn drop(&mut self) {
        if !self.has_ended {
            self.keep(Some(STOPPED.to_owned()));
        }
    }
}

fn what_it_says(result: &Value) -> String {
    let parts = result["content"].as_array().into_iter().flatten();
    let texts = parts.filter_map(|part| part["text"].as_str());
    let longer_than_is_kept = texts.scan(0, |length, text| {
        let is_needed = *length <= LONGEST_ERROR;
        *length += text.len();
        is_needed.then_some(text)
    });
    longer_than_is_kept.collect::<Vec<_>>().join("\n")
}
