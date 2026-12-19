use crate::{
    connectors::{Serving, Source},
    desk::Desk,
    mcp::{Answer, Hidden},
    now_ms,
};
use meh_link::{
    api::calls::{Call, LONGEST_ERROR, LONGEST_TOOL},
    seen,
};
use meh_proto::id::{ConnectorId, ThreadId};
use serde_json::Value;
use std::time::Instant;

pub(super) const LOOK_IN_SETTINGS: &str = ". What it printed is in Settings, under Connectors";
const STOPPED: &str = "It was stopped before it answered";

pub(super) struct Calling<'a> {
    desk: &'a Desk,
    connector: ConnectorId,
    serving: Serving,
    thread: ThreadId,
    tool: String,
    pub(super) its_server_hides: Option<Hidden>,
    at_ms: u64,
    began: Instant,
    has_ended: bool,
}

impl<'a> Calling<'a> {
    pub(super) fn begins(
        desk: &'a Desk,
        thread: ThreadId,
        name: &str,
        params: &Value,
    ) -> Option<Self> {
        let serving = desk.serves_as(thread, name)?;
        let Source::Connector(connector) = serving.source else {
            return None;
        };
        Some(Self {
            desk,
            connector,
            serving,
            thread,
            tool: params["name"].as_str().unwrap_or_default().to_owned(),
            its_server_hides: None,
            at_ms: now_ms(),
            began: Instant::now(),
            has_ended: false,
        })
    }

    pub(super) fn ends(mut self, answer: &Answer) {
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
        let its_own = || self.desk.hidden_for(&self.serving);
        let hidden = self.its_server_hides.clone().unwrap_or_else(its_own);
        let clean = |text: &str, most| {
            let start = hidden.out_of_at_most(text, most);
            seen::on_one_line(&start.text)
        };
        let call = Call {
            thread: self.thread,
            tool: clean(&self.tool, LONGEST_TOOL),
            at_ms: self.at_ms,
            took_ms: self.began.elapsed().as_millis() as u64,
            error: error.map(|error| clean(&error, LONGEST_ERROR)),
        };
        self.desk.connectors().called(self.connector, &call);
        self.desk.tell_connectors();
    }
}

impl Drop for Calling<'_> {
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
